# Phase 5 — Network Distribution, Display Outputs, Capture Sources and NDI

Phase 5 extends `broadcast-native/` beyond the local machine without introducing
a second Programme compositor, mixer or streaming engine. The Phase 2 CPU
compositor remains the only Programme video producer, the Phase 3 mixer remains
the only Programme audio source and Phase 4 remains the owner of RTMP/RTMPS
streaming and local recording.

## 1. Architecture overview

```
Phase 2 Programme compositor ── shared RGBA frame ──▶ ProgrammeInputHub ─▶ Phase 4 encoder/recording
          │
          └── BroadcastCore::publish_programme_frame ─▶ NetworkServer.publish_frame
                                                             │
                                                   one shared JPEG encode
                                                   + LED letterbox variant
                                                             │
                         ┌───────────────────────────────────┼──────────────────────────────┐
                         ▼                                   ▼                              ▼
                 Audience MJPEG                    Stage SSE state layout              LED MJPEG
             (bounded latest frame)         (current/next/notes/countdown/cue)     (configured W×H)
                         │                                   │                              │
                         └──────────── authenticated HTTP server (Tokio) ───────────────────┘
                                              │
                              Remote operator JSON API v5 (operator bearer)
                                              │
                                   mDNS _livepsalm._tcp.local

Phase 2/3 scene/media inputs:
  Display capture (ffmpeg x11grab) ─┐
  Window capture (xwininfo + x11grab)├─▶ shared MediaFrameStore ─▶ software compositor layers
  Browser source (headless Chrome CDP)┘
  NDI source (optional NDI 6 runtime) ─▶ video frames + Programme audio ring
```

Responsibilities are separated into `src/network/auth.rs` (scoped tokens, rate
limiting), `src/network/server.rs` (HTTP/MJPEG/SSE/operator API/client
management/JPEG hub), `src/network/discovery.rs` (mDNS advertiser) and
`src/media/native/{screen,browser,ndi}.rs` (capture/integration workers). The
GPUI Network screen is a thin view over the native core.

## 2. Networking libraries selected and justification

- **Tokio 1.55 TCP/UDP runtime** (already present in the locked dependency set;
  features `net`, `io-util`, `rt-multi-thread`, `sync`, `time`): enough to run
  the server, MJPEG/SSE streams, mDNS UDP socket and discovery timers without
  adding a web framework. No Axum/Hyper/Tungstenite dependency was added.
- **Small purpose-built HTTP/1.1 parser/writer**: the route surface is small
  and versioned; a strict header/body size limit (16 KiB headers, 512 KiB
  bodies), request timeouts, `Connection: close` for unary responses and
  streaming routes keeps the implementation auditable. Unsupported methods
  return 405/404 JSON.
- **FFmpeg MJPEG encoder workers**: two persistent supervised FFmpeg MJPEG
  processes (audience raw-RGBA→MJPEG, LED raw-RGBA→scale/pad→MJPEG) run off the
  client paths; each produces JPEG frames parsed from `image2pipe`, and one
  shared audience JPEG/LED JPEG is fanned out to all compatible clients (no
  per-client encode). `image` crate is used by Browser screenshot decoding and
  test verification.
- **mDNS/DNS-SD**: small RFC 1035 encoder/decoder over Tokio UDP multicast
  (`224.0.0.251:5353`), no mandatory third-party dependency. Failure to bind or
  join multicast is reported as discovery diagnostics while the HTTP server and
  manual IP/port connection continue working.
- **NDI**: dynamic loading of the installed NDI 6 runtime (`libndi.so.6`) via
  `dlopen`/`dlsym`; no link-time SDK dependency and explicit diagnostics when
  the runtime is absent.
- **Browser**: persistent headless Google Chrome/Chromium via Chrome DevTools
  Protocol over a minimal RFC 6455 WebSocket client; no CEF/Electron webview
  dependency in the native binary.
- **Display/window capture**: `ffmpeg` x11grab plus `xwininfo` geometry.

## 3. LAN delivery

- Configurable bind address (`0.0.0.0` LAN, `127.0.0.1` reverse-proxy only) and
  port (`0` supports OS-assigned ephemeral ports for tests).
- Server start is synchronous about binding: address-in-use returns an explicit
  error and leaves any existing server untouched. The Tokio runtime runs in its
  own thread and never blocks GPUI, compositor or mixer threads.
- Display pages live at `/display/audience`, `/display/stage`, `/display/led`.
  The token is placed in the URL **fragment** (`#token=...`), which browsers do
  not send to the server; the page JavaScript sends it as
  `Authorization: Bearer <token>`.
- Audience and LED fetch an MJPEG stream
  (`/api/v5/displays/{audience|led}/stream`). Stage consumes SSE
  (`/api/v5/displays/stage/events`). Single-frame snapshots are available at
  `/api/v5/displays/{kind}/snapshot.jpg`.
- Client browsers automatically reconnect with exponential backoff. The viewer
  pages request fullscreen on click and use minimal chrome.
- Network clients only receive frames while connected; server shutdown cancels
  streams and clears client slots so a restart can rebind the same port.

### Media distribution policy

- Programme frames are published by `BroadcastCore::publish_programme_frame`
  into a single latest-frame slot. Two MJPEG encoder worker threads (audience
  and LED) wake on a condition variable, write the latest raw frame to their
  persistent FFmpeg MJPEG process and parse concatenated JPEG frames from
  `image2pipe`, encoding only while `active_streams > 0`. Slow/restarted FFmpeg
  processes are reported and respawned on pipe failure.
- Every MJPEG consumer reads the shared encoded JPEG by sequence number; a
  client that falls behind skips intermediate frames (latest-frame-wins) and
  records `frames_dropped`. Writes have a 2-second timeout; a stalled client is
  disconnected without blocking the compositor, encoder or other clients.
- SSE clients receive the latest state revision via a Tokio watch channel
  (coalesced last-value-wins), with a 5-second write timeout and 15-second
  keepalive. Slow SSE clients are removed on timeout.
- Each client has an ID, type, remote address, transport, status, last activity,
  frames sent/dropped, bytes sent, delivery latency, smoothed frame rate and
  queue-pressure metric. Connection limit (`max_clients`) is enforced when a
  stream/SSE client registers; excess requests receive 503.
- Metadata/timestamp/sequence preservation: FLV-level sequence/timestamp is
  preserved into the Programme hub; network frames carry `X-Frame-Sequence` and
  `X-Frame-Timestamp-Ms` headers and diagnostics compute delivery latency from
  the authoritative Programme timestamp.

## 4. Internet delivery

The native server intentionally speaks HTTP on the bind interface and requires
bearer tokens for every media/control endpoint (except the static display page
and `/api/v5/health`). For internet delivery it is designed to sit behind a TLS
reverse proxy such as Caddy, nginx or a tunnel/VPN:

1. Set **Bind address** to `127.0.0.1` (or LAN address), configure a port and
   optionally set **Public HTTPS base URL** (e.g. `https://broadcast.example.com`)
   and enable **Deployed behind a TLS reverse proxy**.
2. Terminate TLS at the proxy and forward to the native server. A sample Caddy
   config is provided in `deploy/Caddyfile.example`.
3. Open only the TLS port publicly; keep the backend port private.
4. Use operator/display tokens generated in the Network screen. Revoke or rotate
   them as needed. Tokens are scoped and expiring.

NAT traversal/relay infrastructure is **not** implemented inside the server;
public reachability requires port forwarding, a public host/VPS, or a relay
tunnel (Cloudflare Tunnel/WireGuard/Tailscale/SSH reverse tunnel). The server
does not claim to create public internet connectivity on its own, and no
unauthenticated public media endpoint exists. This deployment path is
documented and configurable; live public-internet testing was not available on
the isolated test host (localhost LAN endpoints were validated).

## 5. Media transport trade-offs

| Transport | Selected for | Latency/behaviour | Trade-offs |
| --- | --- | --- | --- |
| **MJPEG over HTTP** | Audience and LED | Low LAN latency, one shared JPEG encode, latest-frame skipping | Higher bandwidth than H.264; no audio stream; simple and reliable for LAN/displays |
| **SSE (HTTP text/event-stream)** | Stage state | Low-latency state push, last-value coalescing, auto reconnect | Text/state only; not for raw video/audio |
| **Versioned JSON HTTP** | Remote operator | Explicit commands/events, role auth, timeout/retry | Request/response, not a real-time media transport |
| **WebRTC** | Evaluated for internet media | Best low-latency internet video/audio with congestion control | Requires signalling/ICE/STUN/TURN and a much larger dependency/codec stack; deferred |
| **WebSocket binary** | Evaluated | Full-duplex binary frames | Needs custom framing/reconnect/congestion policy; not needed for MJPEG/SSE displays |

No unnecessary per-client encoding occurs: audience/snapshot consumers share one
JPEG; LED consumers share one resized JPEG variant.

## 6. Audience, stage and LED output implementation

- **Audience**: full-screen Programme display (`/display/audience`), preserves
  aspect ratio (`object-fit: contain`), low-latency MJPEG, automatic reconnect,
  click-to-fullscreen, minimal status overlay.
- **Stage**: distinct confidence-monitor layout (`/display/stage`) rendered from
  SSE state, not an audience duplicate. Header shows current reference/scene,
  Programme clock/countdown; cue banner supports operator stage messages/flash;
  main area shows current scene text (multi-line); panels show **Next** (Preview
  scene content) and **Notes** (operator speaker notes), close to the legacy
  stage display. Countdown target/title/remaining/running are supported through
  the operator protocol. The stage does not render a competing Programme video
  compositor; it consumes scene text/state and its own clock.
- **LED**: full-screen Programme MJPEG (`/display/led`) with configurable
  `led_width`/`led_height` (even/clamped 64–7680×4320). The encoder letterboxes
  the authoritative Programme frame into the configured canvas with black bars,
  preserving aspect ratio and low-latency updates. Full-screen click/reconnect
  behaviour matches Audience.

## 7. Authentication and security architecture

`network/auth.rs` implements:

- 256-bit OS-random bearer tokens (URL-safe base64), constant-time comparison,
  expiry (default 24 h; generated tokens configurable TTL) and individual
  revocation.
- Separate scoped roles: **Audience**, **Stage**, **LED** (read-only, each only
  allowed its own display endpoints) and **Operator** (status, remote commands,
  all displays). Display tokens cannot issue operator commands or read
  `/api/v5/status`; operator tokens can access all display endpoints.
- Token values are returned only by generation/links API to the operator UI;
  `NetworkSnapshot`/diagnostics contain metadata (role, label, last 4, expiry,
  id) and never token values; logs never contain tokens.
- Per-IP fixed-window rate limiting (default 240 req/min; configurable) on API
  endpoints, plus `max_clients` connection limits for streaming clients.
- Protected media/control endpoints require `Authorization: Bearer` or
  `X-LP-Token`; no query-string token is required. Static display pages contain
  no credentials or live data. Stream keys from Phase 4 remain redacted.
- Internet deployment uses TLS termination at a reverse proxy and binds the
  native HTTP server to loopback/private interface; see §4.

## 8. Network discovery

`network/discovery.rs` runs an optional mDNS advertiser while the server is
running:

- Service: `_livepsalm._tcp.local`
- Instance: `Live Psalm <host>._livepsalm._tcp.local`
- SRV target: `<host>.local` with configured port
- TXT: `protocol=livepsalm.v5`, `version=5`, `service=...` (no credentials)
- A record: local IPv4 address
- Responds to service/instance/host queries and periodic announcements;
  handles bind/multicast failure by setting a diagnostic status without
  affecting manual IP/port connections or the HTTP server.
- Manual IP/port connection always works and remains the fallback.

## 9. Remote operator protocol

Versioned `livepsalm.network.v5` (protocol version `5`) over
`/api/v5/status` (GET) and `/api/v5/commands` (POST), operator bearer required.
All commands are explicit JSON, with version/protocol validation, 512 KiB body
cap, 5-second core response timeout, and clear 400/401/403/409/429/503/504
errors:

| Command | Authorised role | Action |
| --- | --- | --- |
| `take_live` | Operator | Take Preview live (same transition path as UI) |
| `select_preview` (`scene_id`) | Operator | Select Preview scene |
| `start_streaming` / `stop_streaming` | Operator | Phase 4 streaming control |
| `start_recording` / `stop_recording` | Operator | Phase 4 recording control |
| `stage_message` (`message`, `flash`) | Operator | Stage cue banner |
| `speaker_notes` (`notes`) | Operator | Stage notes |
| `countdown` (`remaining`, `running`, `target`, `title`) | Operator | Stage countdown state |
| `refresh_devices` | Operator | Refresh media/NDI catalog |

`GET /api/v5/status` returns the cached authoritative state (Programme/Preview
scene ids/names/text, session phase, broadcast/recording summary, stage state,
diagnostics tail) plus server/client/token metadata. The state is synced on
`BroadcastCore::tick`; commands are queued to the core and executed on the core
thread, preserving Preview/Programme semantics. Display roles are rejected with
403 on operator endpoints.

## 10. NDI integration

`src/media/native/ndi.rs` loads the NDI 6 runtime dynamically:

- Runtime search: `NDI_RUNTIME_DIR`/`NDI_RUNTIME_DIR_V6`, common per-user SDK
  locations (`~/.local/lib/ndi`, `~/.local/opt/ndi-sdk/lib`,
  `~/NDI SDK for Linux/...`), system library paths, installed Flatpak DistroAV
  runtime if present, then loader names `libndi.so.6`/`libndi.so`.
- Discovery: `NDIlib_find_create_v2` + `NDIlib_find_wait_for_sources` polling
  window (default catalog refresh 200 ms; capture lookup up to 10 s).
- Capture: `NDIlib_recv_create_v3` with `RGBX_RGBA` highest-bandwidth,
  progressive-only; receives video (`NDIlib_recv_capture_v3`) and audio
  (`NDIlib_audio_frame_v3_t`, FLTP planar) in one worker, frees frames with
  `NDIlib_recv_free_video_v2`/`NDIlib_recv_free_audio_v3`.
- Video conversion supports RGBA/RGBX/BGRA/BGRX (copy/alpha handling) and UYVY
  YUV→RGBA; frames publish to the shared `MediaFrameStore` with monotonic
  timestamps and appear in Browser/NDI scene layers.
- Audio converts FLTP planar to interleaved 48 kHz stereo f32 with linear
  resampling for non-48 kHz sources and feeds the existing Programme mixer
  through an `AudioChannelSource::Ndi { source_key }` ring; no second mixer.
- Failure/recovery: source disappearance/connection error fails the worker; the
  media engine retries with the standard 200/400/800/... backoff, releases the
  receiver on stop/drop and reports status/restart/frame metrics. Browser
  elements with `ndi://<percent-encoded source name>` select NDI sources.
- **Availability:** the runtime is optional; if absent, discovery/capture return
  explicit errors and the Network/Diagnostics UI labels NDI unavailable. No fake
  NDI source is inserted. In this environment NDI 6.4.0.2 was installed at
  `~/.local/opt/ndi-sdk/lib/libndi.so.6` and real discovery + video/audio
  reception were validated against an in-process NDI sender (see tests).

## 11. Browser source, display capture and window capture

- **Display capture (`VideoSourceKind::Display`)**: `xwininfo` enumerates the
  active X11 display and root geometry; `ffmpeg -f x11grab -framerate N
  -video_size WxH -i DISPLAY` streams raw RGBA into `MediaFrameStore`. The
  compositor draws the real frame into Capture layers with fit/radius/blur; the
  editor provides a display picker and refresh.
- **Window capture (`VideoSourceKind::Window`)**: `xwininfo -root -tree` lists
  capturable windows with titles/geometry; selection uses
  `xwininfo -id <id>` for absolute position/size and x11grab input
  `DISPLAY+X,Y`; frames flow through the same media store/drawing path. Missing
  windows/disconnects surface as source errors and retry via the media engine.
- **Browser source (`VideoSourceKind::Browser`)**: a persistent headless
  Chrome/Chromium instance is launched with remote debugging and controlled
  through CDP (`Page.navigate`, device metrics override,
  `Page.captureScreenshot` JPEG), decoded with the existing `image` crate and
  published as RGBA frames at the element's requested frame rate/size. It uses
  installed Chrome (`google-chrome`/`chromium`, `LIVEPSALM_BROWSER_BIN`); if no
  browser is installed the source reports an explicit error and the compositor
  shows its labelled placeholder. NDI `ndi://` URLs route to the NDI path
  instead.
- Scene activation (`build_media_requirements`), compositor `LayerContent`, and
  the editor inspector were extended for all three; renderer placeholders are
  used only while no frame is available or on explicit errors (warnings update
  when the real source delivers frames). X11/Linux is the verified platform;
  non-Linux returns explicit errors.

## 12. Client management UI and diagnostics

A new **Network** screen (native GPUI, same design language, subtle hairline
borders restored on cards) provides:

- Server bind address, port, LED dimensions, public HTTPS base URL, discovery
  and TLS-proxy switches, start/stop, listening/status/uptime/errors/discovery
  state.
- Generate/revoke audience, stage, LED and operator credentials; reveal/copy
  tokenised display links (`#token=...`) and operator bearer token only in the
  operator UI (never diagnostics/logs); token metadata list with expiry.
- Connected clients list with type/address/transport/status/latency/fps/bytes/
  dropped frames/path and Disconnect action.
- NDI runtime/path/error, discovered source list, refresh, and “Add as layer”
  for the active/editor scene.

Diagnostics adds a **Network distribution & NDI** panel with server status,
listening address, active/total clients, bytes/frames/drops/JPEG encodes,
uptime, discovery state, LED/TLS deployment info, client rows, NDI runtime/error/
sources and NDI video source diagnostics (phase, dimensions, fps, frames,
dropped, restarts, errors). The Broadcast UI live-frame condition includes active
network clients so Programme frames continue to be published for displays.

## 13. Tests and results

Phase 5 automated tests (all run by `cargo test --offline --workspace`):

- Network unit tests (`network/auth.rs`, `network/discovery.rs`,
  `network/server.rs`): token scoping/revocation/expiry, mDNS response/question
  parsing, config normalization, LED letterbox sizing, role authorization.
- `tests/phase5_tests.rs` (3 integration tests):
  1. server start/stop/restart, port-conflict error, health endpoint,
     missing/invalid/wrong-role token rejection, token revocation/generation,
     remote operator command executing on core tick (`select_preview`) and
     status reflecting updated state;
  2. audience + LED + stage SSE clients against real `BroadcastCore` Programme
     frames: HTML pages, SSE initial/updated stage notes/cue/countdown, shared
     encoded JPEG sequence, audience JPEG 320×180, LED JPEG 240×160, client
     metrics, explicit slow-client disconnect cleanup, healthy stream continues;
  3. stalled/unread client alongside a healthy display client: healthy receives
     frames, server remains responsive, stalled client isolated and slot
     cleanup/restart validated.
- `tests/phase5_capture_tests.rs`: real Xvfb display/window capture (ffmpeg
  x11grab + xwininfo/xmessage) and real headless Chrome browser source capture
  (color data URL 320×180) through the native media engine/store, verifying
  frames, dimensions and representative pixels.
- `tests/phase5_ndi_tests.rs`: real NDI 6 discovery + video/audio reception from
  an in-process NDI sender (`libndi.so.6` required; skips only if runtime is not
  installed): verifies discovered source, 320×180 video frames and non-zero
  Programme scene audio from FLTP stereo audio.
- **Existing suites preserved:** all Phase 1–4 tests remain passing (see final
  report/README for totals).

### Validation environment

- Linux x86_64 Ubuntu 26.04 test VM, Xvfb 1440×900/640×480, Google Chrome
  159.0.8154.112, FFmpeg 8.0.1, NDI SDK Linux 6.4.0.2 runtime at
  `~/.local/opt/ndi-sdk/lib/libndi.so.6`, NDI test sender in-process.
- Real localhost HTTP/MJPEG/SSE, X11 capture, headless browser and NDI
  video/audio reception were exercised. No public-internet host/TLS certificate
  or external NDI device was available; those deployment steps are documented
  and the local paths are tested.

## 14. Performance and limitations

- Release measurement on this Linux x86_64 VM (1280×720 30 fps loopback,
  audience 720p + LED 640×360, 330 paced Programme frames over 10.89 s):
  **30.30 audience fps**, **0.75 MB/s** audience MJPEG, **331 LED frames**
  (**0.27 MB/s**), both clients sustained without drops (`encoded=334`,
  8.30 MB encoded), whole test process **148% CPU** (includes the software
  compositor and both FFmpeg MJPEG workers). Debug builds are notably slower
  (software compositor and tests), so release builds are recommended for live
  use. MJPEG bandwidth is higher than H.264; WebRTC remains the future
  low-bandwidth internet media path.
- Latest-frame-wins MJPEG drops intermediate frames for slow clients instead of
  queueing; the frame sequence/dropped counters expose this. Write timeouts are
  deliberately short so a sleeping tablet cannot hold resources indefinitely.
- Stage layout consumes scene text/operator notes/countdown/cue. Legacy rich
  slide objects (themes, bibleMeta, media backgrounds, applause/ticker) are not
  modeled natively in Phase 5; the native stage page shows current/next scene
  text and operator notes/countdown/message with the legacy dark stage layout.
  Full speaker-notes/presentation workflow parity is partial.
- Browser source requires installed Chrome/Chromium; capture is screenshot-based
  CDP at the configured fps and does not capture browser audio (not part of the
  Browser source audio path). X11/Linux only; Wayland native capture is not
  implemented (XWayland works).
- NDI requires the optional NDI 6 runtime; audio conversion uses linear
  resampling to 48 kHz; NDI source discovery/capture was validated with an
  in-process sender, not a physical third-party NDI device. Only receive is
  implemented (NDI output/send is deferred).
- Public internet delivery requires a TLS reverse proxy/tunnel and public
  hosting/NAT configuration outside the app; the native server itself is HTTP
  with bearer auth. No built-in TURN/relay/WebRTC infrastructure.
- Discovery uses a minimal multicast responder; interface changes cause
  periodic announcements and bind/join failures are reported, but advanced
  multi-interface DNS-SD conflict resolution is not implemented.
- Token storage is process memory only (rotates on restart); no persistent
  credential vault. Tokens appear only in operator UI links/near hash fragments;
  no unauthenticated media endpoints. Rate limits are per-IP fixed windows.

## 15. Phase 6 / future deferrals

1. WebRTC/TURN low-bandwidth internet media and TLS termination inside the app
   (currently external reverse proxy/tunnel).
2. Full stage/presentation parity: rich slide metadata/themes, countdown
   auto-actions, media backgrounds/audio and stage view modes.
3. NDI send/output, NDI audio per-channel routing UI and physical-device
   validation across Windows/macOS/Linux SDK builds.
4. Native Wayland portal/pipewire display capture, multi-monitor geometry and
   browser audio capture/headless engine alternatives.
5. Persistent token vault/rotation policies, multi-factor operator auth and
   structured remote audit log.
6. OBS integration remains explicitly excluded; LAN/stage/LED display windows
   as native secondary GPUI windows, packaging/installers and CI hardware tests.


## 16. Phase 5 finalization

Phase 5 is complete for the Linux/native scope documented above: the
authenticated network server, display pages, remote operator API, discovery,
native output-window feed integration, capture sources and optional NDI receive
are implemented and covered by `phase5_tests`, `phase5_capture_tests` and
`phase5_ndi_tests`. Remaining deployment/hardware deferrals (persistent token
vault, WebRTC/TURN, in-app TLS, richer stage parity, NDI send/physical-device
validation, Wayland capture and Windows backends) are tracked under Phase 6/7 in
`PHASE6_NETWORK_EXTERNAL_MEDIA.md` (Phase 6 is now complete for host-verified
scope; remaining hardware/platform/deployment validation is in Phase 7).
