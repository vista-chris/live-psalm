# Live Psalms

A desktop worship presentation system for Windows and Linux. It runs a service
from a song library, an offline Bible and a media vault, and drives a projector,
a stage monitor and an LED wall from one operator screen.

Built with Electron, React and TypeScript. Everything works offline.

## What it does

**Run a service.** Build an order of service from songs, scripture, media,
announcements and countdowns. Items reorder by drag, sections divide the service
into parts, and each item keeps its own speaker notes.

**Preview before you project.** Selecting an item loads it into Preview only.
Nothing reaches the screen until you press Go live, Enter, or double-click a
slide. Preview and Program sit side by side with the current slide, the next
slide and a slide strip for the selected item.

**Project to several outputs.** The audience screen, a stage confidence display
and an LED wall can each be opened independently. Outputs carry the live slide,
the countdown, speaker notes to the stage, and lower-third announcements.

**Take it live with a real transition.** Cut, fade, dissolve, wipe, slide or
zoom between Preview and Program. Both frames are captured, so the outgoing
slide stays visible during the transition instead of disappearing; the Program
monitor previews the same motion. Choose the type and duration in the footer.

**Build scenes faster.** The scene editor now copies/cuts/pastes elements,
snaps to the canvas and to other elements, aligns to any edge or centre, and
offers 16:9, 9:16, 1:1 and 4:3 canvas presets. Locked elements stay put.
Text elements can bind to **Countdown** to show the active countdown timer
(including `+` overtime) in scenes.

**Watch every scene at once.** **Multiview** beside the Slides/Scenes switch
shows all scenes in a full-screen grid with PGM/PVW markers; click to preview,
double-click or Take to broadcast. Cameras are live on the PGM/PVW tiles.

**Read the Bible offline.** 30 translations ship with the app: 28 English
versions plus Swahili `SUV` and `RSUV`. A second translation can run in parallel
on the same screen, and full-text search works across the library.
The Bible browser has Old Testament, New Testament and **All books** tabs.
From a selected chapter or verse, **Make presentation** creates a normal
editable presentation in the presentation library — each verse becomes one
slide with an editable reference and Scripture text.

**Design slides in place.** Font, size, alignment, colours, background image or
motion loop, overlay strength and lower-third layout are edited from the Slide
settings panel without leaving the workspace.

**Work in the dark.** The interface is deliberately neutral and quiet so the
projected image stays the brightest thing in the room. Colour is used only for
program state: red for live, steel blue for preview.

## Interface

The operator screen has four regions:

| Region | Purpose |
| --- | --- |
| Top bar | Service identity, save state, search, outputs, service file |
| Library (left) | Songs, Bible, ticker announcements, media and themes |
| Workspace (middle) | Preview and Program monitors, slide strip, operator tools |
| Service (right) | Order of service, live indicator, item actions |
| Bottom bar | Transport, transition, countdown, screen overrides |

Slide settings open as a panel from the workspace toolbar. Dialogs (settings,
Bible version picker, song editor, search, streaming) follow the same visual
system; `docs/design-system.md` records the rules.

## Streaming

Live output to YouTube, Facebook or Twitch is driven by ffmpeg, which has to be
installed on the machine running the app. Live Psalms looks for it on `PATH` and
in the usual install folders (`winget`, Chocolatey, Scoop, `/usr/local/bin`).

The default **Audio input: Microphone + programme audio** is an OBS-style
combined mixer: the selected physical microphone/line and the active Broadcast
Scene's media/NDI/audio-input mix are summed into one encoder destination. Each
channel has its own gain and mute; changes apply live. Microphone-only,
Programme-only and Silent modes remain available. The audio meter, encoder,
recording and confidence monitor follow the same mix. If the microphone is
unplugged mid-service the stream keeps running, programme audio continues, and
the microphone reconnects automatically (logged). The **Sync offset** setting
delays audio against video in every encoder mode.

In the Scene editor, enable **Media audio** on a media element to mix its sound
(with a live **Volume** control) into the same scene track that feeds the
encoder and the broadcast audio meter. Preview canvases stay silent. In
Programme-audio mode, removing or disabling all scene audio falls back to the
selected microphone; the source is reattached without stopping the shared
scene track. In Microphone / line mode the physical input is used directly.
The same selected source feeds the **Monitor** confidence output as well as
the meter and encoder.

Media delivery from the renderer to the encoder is bounded: the renderer waits
for encoder writes and Node.js `drain` acknowledgements, WebM/audio packets are
never silently dropped, and WebCodecs video under congestion resumes only on a
recovery keyframe. Unrecoverable congestion is reported as a stream error;
stopping waits for pending media to flush.

The WebCodecs path preserves encoder presentation timestamps on a common
session clock, wraps H.264/AAC in timestamped MPEG-TS and sends that to
FFmpeg's stdin. FFmpeg copies the H.264 produced by the actual selected
encoder and resamples audio (`aresample=async=1`) to absorb clock drift and
device-recovery discontinuities; the **Sync offset** is applied once there.
Video/audio encoder failures are retried from the resolved configuration with
a new keyframe, and an unrecoverable failure stops the whole session so the
broadcast reconnect loop can restart it. The real FFmpeg sync tests measure
the decoded position of a video flash and audio beep under normal timing,
audio delay, 1 % clock drift and a timestamp discontinuity.

Broadcast diagnostics expose one record per session with unique session and
process IDs, startup/readiness timing, actual codec and MediaRecorder MIME
type, encoder queues, dropped frames/packets/bytes, transport latency,
audio drift, A/V timestamp offset, FFmpeg errors and recording finalization.
Main enriches `stream-stats` with a diagnostics snapshot and WebCodecs
`onStats` is merged into the shared stream-status store.

The native FFmpeg supervisor drains queued relay data, closes FFmpeg stdin
gracefully and waits for exit before escalating SIGINT → SIGKILL against the
whole child process group. Expected stops are distinguished from crashes and
unexpected signals, and startup/input-drain/exit watchdogs are independent.

If the encoder shows as missing right after installing it, the app is probably
holding the `PATH` it started with. Use **Locate ffmpeg…** in Stream setup to
pick `ffmpeg.exe` once; the path is remembered. The browser dev preview cannot
start the encoder at all — use the desktop build for streaming.

The publish path was verified against a local RTMP receiver (H.264 720p30 +
AAC), and the YouTube and Facebook ingest endpoints are reachable from this
machine. Authenticated publishing still needs your own stream key. On modest
hardware, 720p30 is the reliable profile; 1080p30 may drop frames unless the
VA-API encoder is selected.

## Network outputs and security

Stage tablets, phones and the LED wall can open an output over the local
network. Every one of those links now carries a session token: display links
are read-only, and the token expires when the app restarts. A separate operator
token exists for a remote-control client (the built-in displays never send
commands).

Copy the links from **Settings → OBS and network**. If a link leaks, press
**Regenerate links**; every outstanding link stops working immediately. Devices
that open the server root without a token see the app shell but cannot read the
service or send a command.

The app binds its display server on all interfaces by default. See
`docs/BUILD_AND_RELEASE.md` if you need to restrict it to a single interface or
keep the Chromium sandbox on Ubuntu 23.10+.

### Shared program feed

The Audience output renders independently, like the LED wall: its own
background, camera, scrim, text/presentation foreground and audience-only
ticker, alert and countdown overlays. When **Show Livestream on Audience** is
enabled, the shared program feed overlays that picture (the same feed the LED
wall uses); otherwise Audience stays fully independent.

The feed follows the program canvas up to 1920 px wide, so a 1080p output gets it
1:1 for browser/network MJPEG. Electron LED/Program feed windows instead
receive raw RGBA IPC frames up to 30 fps (max 1920 px wide), so no JPEG round trip
is involved there. It is only produced while something is watching, so it is
free when unused.
Network displays can consume the same stream at
`/api/program-feed?token=<display token>` (multipart MJPEG); the display links in
**Settings → OBS and network** carry `feed=1` automatically while the setting is
on. `?output=program` opens a bare feed window for an extra display.

The Scene Editor preview is capped to 960x540 at 20 fps and drag updates are
coalesced; static SceneCanvas surfaces otherwise skip idle repainting, while
live camera/media/browser/NDI and animated scenes retain their cadence.

## Stream resilience and scene activation

The WebCodecs stream path adapts its bitrate live from transport queue pressure,
latency, dropped packets and keyframe-recovery state, then probes back up when
the connection is stable. The learned bitrate is retained across reconnects.
Reconnects now allow 20 jittered exponential-backoff attempts (capped at 60 s
between tries) instead of stopping after roughly 31 seconds.

Scene surfaces use an explicit activation graph. Hidden elements stop acquiring
camera/browser/media/NDI sources and no longer contribute audio; visible nested
scenes are walked with cycle protection.

## Keyboard

| Key | Action |
| --- | --- |
| `Ctrl` `K` | Search songs, scripture, media and the service |
| `Enter` | Take the previewed slide live |
| `Up` / `Down` | Previous / next slide |
| `Alt` `Up` / `Alt` `Down` | Previous / next service item |
| `B` | Black out the screen |
| `Esc` | Clear the live slide text |
| `L` | Show the logo |
| `F` | Freeze the current frame |

## Downloads

Builds are published on the
[releases page](https://github.com/fr4nk1-3/Live-Psalm/releases):

| File | Description |
| --- | --- |
| `LivePsalms-Setup.exe` | Windows installer |
| `LivePsalms-Windows-Portable.exe` | Windows portable build |
| `LivePsalms-Ubuntu-amd64.deb` | Debian/Ubuntu package |

Windows 10 or later, or a recent 64-bit Linux distribution.

## Development

```bash
npm ci               # install the locked dependencies
npm start            # launch the desktop app (keeps the sandbox when possible)
npm run dev          # Vite dev server only (browser preview)
npm run build        # typecheck and build the web assets
npm run build:native # build the Linux native engine and NDI receiver
npm run build:win    # Windows installer and portable build
npm run build:deb    # Ubuntu package
```

Requires Node.js 20 or later, and `ffmpeg` on `PATH` (or chosen in Stream
setup) for streaming and recording.

### Tests

```bash
npm run test:all     # typecheck + unit + OBS protocol + native regression + soak
npm test             # vitest: renderer and Electron modules
npm run test:node    # OBS WebSocket v5 protocol (node:test)
npm run test:native  # builds the engine and exercises the real ffmpeg
npm run test:soak    # repeated start/encode/stop cycles, leak checks
```

The Ubuntu CI job runs a short 2×15 s native soak after the native regression
suite; local `test:all` uses the full default soak (3×60 s). The long soak is a
real FFmpeg stream/encode/stop cycle that checks RSS, file descriptors,
orphaned processes and final recording duration.

The native suite includes a deliberate deadlock regression: a fake encoder that
never reads stdin while flooding stderr must be detected, killed and reaped.

### Documentation

| Document | Purpose |
| --- | --- |
| `docs/AUDIT.md` | verified findings, severity, fixes and tests |
| `docs/ARCHITECTURE.md` | process/thread model, media paths, queues, security model |
| `docs/IPC_PROTOCOL.md` | renderer↔main channels, engine protocol, LAN API, OBS |
| `docs/BUILD_AND_RELEASE.md` | platform matrix, sandbox notes, release process |
| `docs/MIGRATION.md` | 1.0.0 → 1.1.0 behaviour changes (tokens, OBS, streaming) |
| `docs/IMPLEMENTATION_REPORT.md` | delivery record and remaining work |
| `docs/design-system.md` | the interface contract (unchanged) |

## NDI input (Linux)

Live Psalms can receive NDI sources (cameras, phones, NDI senders) as scene
video inputs. NDI input needs the NDI 6 runtime installed on the machine (NDI
Tools 6.x or the NDI SDK runtime); the runtime is not bundled with the app.

1. Install the NDI 6 runtime so `libndi.so.6` is available. A user-local
   install under `~/.local/opt/ndi-sdk/lib` works without root; the receiver
   also checks `~/.local/lib/ndi` and the system loader path.
2. Build the native bridge: `make -C native` (or `npm run build:native`).
3. Open the scene in the **scene editor**, click **NDI**, click **Discover**,
   pick a source and click **Add NDI**. The source is added to that scene.
   Discover listens for the full discovery window and bypasses the short
   source cache, so all active NDI sources are listed.

The receiver bridges the NDI video feed to the existing MJPEG scene-source
pipeline. NDI audio is not routed yet. NDI input is currently enabled on Linux;
other platforms report it as unavailable. If the runtime is somewhere else,
start the app with `NDI_RUNTIME_DIR=/path/to/ndi/lib`; `~/.local/lib/ndi` and
`~/.local/opt/ndi-sdk/lib` are checked automatically.

NDI receiver quality, frame-rate cap, maximum width, **Behavior** (Pause /
Keepalive / Reset), **Timeout** (keep the last frame / clear after 3 s),
**Bandwidth** (Highest default / Lowest / Audio Only), **Audio/Video Sync**
(Network / Source Timing), **Framesync (experimental)**, **Request hardware
acceleration**, **Fix alpha blending**, **Latency Mode** (Normal, Low,
Lowest) and **Enable audio** are configured in **Settings → OBS and network
→ NDI input**. Changes apply immediately by restarting active NDI receivers;
a **Restore NDI defaults** button resets only this group. Hardware acceleration
sends the NDI hardware codec metadata, Framesync uses the NDI framesync API,
NDI audio is routed into the scene audio mix, and the 3-second clear timeout
also handles silent source stalls. Paused receivers are reaped after 2 minutes
without a viewer; receiver names include the source name, and discovery results
are cached for 5 seconds.
If one NDI source looks behind while OBS is smooth, it is usually that source's
higher frame rate, motion or audio load. Set **Frame rate cap** to 60 for a
60 fps source, keep **Bandwidth** on Highest, and try a lower **Max width**
(1280). Leave **Framesync** off unless needed; it is
experimental and adds buffering. Disable **Enable audio** if NDI audio is not
used. The NDI display path is now OBS-like raw pixels: the native receiver
converts to RGBA, resizes to Max width and streams RGBA8 over loopback `/raw`
directly to a shared canvas — no JPEG encode/decode round trip. NDI canvases
paint at the configured receiver frame rate, and matching-rate frames are no
longer dropped by wall-clock jitter. Legacy MJPEG remains for HTTP cameras and
as a fallback; **JPEG quality** applies only to that legacy path, not to the raw
NDI display path.
Pause/Keepalive receivers stay available while hidden; Reset stops and restarts
them on the next view. Receivers are shared per source and owned per window,
terminated if the window or last viewer goes away before startup completes,
and restarted with a new loopback URL after a crash (three attempts within the
stability window).
The renderer receives `ndi-receiver-state` updates and reattaches its image when
the receiver recovers. The native receiver does no RGB conversion, scaling or
JPEG encoding while its frame hub has no viewers. OBS connections also
re-provision and replay the latest slide after an automatic reconnect, and the
startup probe uses the configured OBS WebSocket endpoint rather than a fixed
localhost port.

## Project layout

```
electron/                 Electron main process, output windows, IPC
src/
  components/             Operator interface
  components/ui/          Shared interface primitives (shadcn/ui style)
  data/bibles/            30 offline translations and a manifest
  services/               Storage, Bible loading, import, broadcast, media vault
  lib/                    Utilities
  App.tsx                 Application shell and service state
docs/design-system.md     Interface rules
```

## Keyboard-first notes

The playlist is focusable: arrow keys move between items, `ArrowRight` and
`ArrowLeft` expand or collapse the slide list, and `Enter` takes the selected
item live. All operator shortcuts are suspended while a dialog is open.

## License

MIT
