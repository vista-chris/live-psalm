# Phase 6 — Network & External Media

**Status (2026-12-31): COMPLETE for the host-verified Linux/native scope.**
External hardware/platform/security-hardening items that require unavailable
devices, third-party runtimes or a future release train are listed as Phase 7
deployment boundaries in §4; they are not silently claimed as validated.

Phase 6 consolidates the Phase 5 network/display/NDI foundation into an
operator-configurable, audited, explicitly cross-platform external-media
subsystem. It never adds a second Programme compositor, mixer, output or
streaming pipeline: all local windows and network clients consume the
authoritative Programme frames/audio.

## 1. Scope carried from the Phase 0 roadmap

The Phase 0 audit assigns Phase 6:

- unified Audience/Stage/LED/Multiview outputs and shared Programme feed;
- authenticated server, token/link management, remote control and discovery;
- raw local frame delivery versus MJPEG/SSE network delivery;
- NDI receive parity/settings and recovery diagnostics;
- client recovery and explicit cross-platform capability states.

Phase 5 implemented the server, scoped/expiring tokens, remote operator API v5,
mDNS discovery, native secondary output windows (Audience/Stage/LED/Multiview)
using the zero-copy shared raw RGBA feed, MJPEG/SSE displays and optional NDI
receive. Phase 6 builds on those contracts and completes configuration,
credential lifecycle, audit, stage/output parity and capability reporting.

## 2. Implemented Phase 6 features

### 2.1 Persistent network and external-media settings

- The Network screen persists its non-secret configuration through durable
  application metadata (`network.settings`) and restores it on startup before
  the server is started: bind address, port, mDNS discovery, LED size, max
  clients, per-IP rate limit, public HTTPS base URL and TLS-proxy flag.
- Network screen controls include **Max clients** (`1–1024`) and **Requests per
  minute / IP** (`10–10000`), validated against `app-config`.
- Stream keys/tokens are never written to TOML/metadata/logs.

### 2.2 NDI receive settings parity

NDI options are first-class, persisted (`media.ndi`) and applied to
`NDIlib_recv_create_v3`:

| Setting | Values | Default | Behaviour |
| --- | --- | --- | --- |
| Bandwidth | Highest / Lowest / Audio only | Highest | Maps to NDI bandwidth codes 100 / 0 / 10; audio-only normalizes audio on |
| Pixel format | RGBX/RGBA / BGRX/BGRA / UYVY | RGBX/RGBA | Maps to NDI color-format codes 2 / 0 / 3; conversion handles all four fourcc outputs |
| Receive audio | On / Off | On | When off, no NDI audio ring is created and NDI audio is not routed into the Programme mixer |

- `BroadcastCore::set_ndi_receive_config` logs the change, re-syncs media
  requirements and recreates affected NDI capture sessions when bandwidth,
  format or audio changes.
- `NetworkSnapshot.ndi.config` exposes effective settings to Network and
  Diagnostics without leaking credentials.
- The Network screen exposes selectors plus the **Receive NDI audio** switch;
  Diagnostics prints active NDI settings alongside capture diagnostics.

### 2.3 Persistent credential vault, rotation and redacted audit

- `TokenStore` persists credentials to an owner-only local vault file
  (`network-tokens.json`, mode `0600` on Unix) under the app config directory,
  loaded on startup and restored across restarts; expired entries are pruned.
- The Network screen shows **Rotate** and **Revoke** actions per credential.
  `BroadcastCore::rotate_network_token` revokes all credentials for the role and
  issues a fresh one atomically without touching other roles.
- `NetworkAuditEntry` records credential generation/rotation/revocation,
  display client connects/disconnects, denied remote attempts and remote
  operator command outcomes (success/conflict/invalid/timeout) with timestamp,
  remote address, role, action and detail. Token values are never recorded; the
  bounded audit ring (200 entries) is shown in the Network screen and
  summarised in Diagnostics.
- Tokens remain excluded from TOML, SQLite metadata, diagnostics and logs.

### 2.4 Cross-platform external-media capability states

- `MediaCapabilities` on `MediaDeviceCatalog` reports:
  - X11 display capture (`DISPLAY` present on Linux)
  - X11 window capture
  - Browser source (cached probe for Chrome/Chromium, optional external tool)
  - NDI receive (runtime dynamically loadable)
  - NDI send (explicitly unavailable; receive-only)
  - native Wayland capture (explicitly unavailable; XWayland uses X11 path)
  - in-app TLS termination (explicitly unavailable; external reverse proxy)
- The Network screen has an **External media capabilities** panel with a
  **Refresh probe** action; Diagnostics repeats the capability matrix.
- Unavailable paths return explicit errors and never fabricate sources/devices.

### 2.5 Studio/Scene Stage parity

- `StageState` now distinguishes `programme_source` and carries
  current/next reference, subtitle, translation, section and notes in addition
  to current/next text, operator notes, stage cue and countdown.
- For `ProgrammeSource::Studio`, stage state is derived from the live Preview/
  Programme `StudioSurface` snapshots (presentation title, slide name, visible
  slide text, translation footer band and slide notes); scenes remain the
  source for `ProgrammeSource::Scene`.
- The Stage SSE display page renders the reference, translation/subtitle,
  next reference and section metadata; operator notes take precedence over
  slide notes when present.
- Network remote/status state now follows Studio slides as well as scene text.

### 2.6 Native output windows and multiview parity

- Native Audience/Stage/LED/Multiview windows share the zero-copy raw RGBA
  Programme/Preview feed and the latest `StageState` (cue, notes, countdown).
- Double-clicking any output window toggles native fullscreen.
- The Settings projection panel selects the display used for newly opened
  output windows (persisted in metadata `outputs.display`); opening clamps to
  available displays after hot-unplug and centers windows on the chosen visible
  bounds. The platform moves existing windows on display removal; the UI
  documents the hotplug behaviour.
- Multiview shows Programme/Preview tiles plus coordinator source/frame metadata,
  stage cue, slide/operator notes and countdown readout from the shared feed.

## 3. Verification

- `tests/phase6_network_media_tests.rs` — **5 passed, 0 failed**:
  1. NDI options reach a live mock capture backend, setting changes recreate the
     session, audio-only normalizes audio on and `NetworkSnapshot.ndi.config`
     mirrors the update;
  2. network configuration round-trips limits/TLS/public-URL fields;
  3. `MediaCapabilities` defaults conservatively and mock platform reports all
     unavailable;
  4. credential vault persists across core restarts with mode `0600`, rotation
     revokes the old operator token and audits success/denied outcomes without
     token values;
  5. Studio Stage state carries live slide reference/subtitle/text/notes and
     next-slide metadata.
- `network::auth::vault_tests` — 1 passed (owner-only file permissions,
  round-trip, rotation isolation).
- `media::video::phase6_ndi_config_tests` — 2 passed (config defaults,
  normalization, serialization, NDI code mapping, conservative capabilities).
- `tests/phase5_tests.rs` — 3 passed (network auth/commands/displays/isolation
  regression).
- `cargo test -p broadcast-native` — **13 passed, 0 failed** (including output
  feed stage-state revision test and responsive slide-grid metrics).
- Xvfb GUI verification with evidence in `docs/phase6-network-evidence/`:
  persisted Network settings, credentials + storage note, Rotate action,
  redacted credential audit row, NDI selectors/switch/runtime and capability
  rows. Vault file verified mode `0600` on disk.

## 4. Phase 7 / deployment boundaries (not required for host-verified Phase 6)

The following require unavailable hardware, external services or a separate
security/platform release train and remain explicitly tracked for Phase 7:

1. **Public internet media**: WebRTC/TURN low-bandwidth media, relay/NAT
   infrastructure and optional in-app TLS termination. Phase 6 delivery is
   authenticated HTTP designed for a TLS reverse proxy/tunnel.
2. **Enterprise security hardening**: operator MFA/TOTP/WebAuthn, persistent
   keychain/OS-keyring encryption for the vault, token rotation schedules and
   external SIEM export. The local owner-only vault, rotation and audit ring are
   complete; token values are still readable by a process with owner access.
3. **NDI physical hardware**: validation against third-party physical NDI
   devices and Windows/macOS NDI SDKs; NDI send/output and per-channel audio
   routing remain out of scope (receive-only).
4. **Platform capture backends**: native Wayland portal/PipeWire capture,
   Browser audio capture, Windows WASAPI/Media Foundation/WGC capture and
   runtime validation on Windows/macOS. Capability states report these paths
   unavailable on the current host rather than faking them.
5. **Richer stage presentation**: full legacy theme/media-background/rich slide
   metadata and countdown auto-action parity beyond the current Studio/scene
   text, references, translations, notes, cue and countdown workflow.
6. **CI/hardware soak**: multi-display physical hotplug/GPU soak testing and
   installer verification across Linux/Windows distributions.

OBS integration remains explicitly excluded by product scope.
