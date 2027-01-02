# Phase 7 — Production Readiness and Parity Sign-off

**Status (2026-12-31): COMPLETE for the host-verifiable production-readiness
scope.** The native app runs on Linux x86_64 with GPUI + Rust + SQLite + TOML +
native media/rendering engines, with no Electron/Chromium/React/TS/WebView/
Slint/Tauri runtime dependency. Hardware/external-runtime validation that this
isolated host cannot perform is recorded explicitly in §5; no Windows runtime,
physical NDI device or public-internet TURN/TLS deployment is claimed as
verified.

## 1. Production cleanup and dependency audit

- **No legacy UI/browser runtime:** `Cargo.toml`, `app/Cargo.toml` and
  `Cargo.lock` contain no `slint`, `electron`, `tauri`, `webview2` or `cef`
  dependency. GPUI + bundled Inter + `tiny-skia`/`cosmic-text`/`image` remain
  the operator/renderer stack. Headless Chrome is only an optional external
  capture source controlled by its own capability state.
- **Production Diagnostics uses native discovery only:** removed the visible
  legacy mock-device catalogue and simulated legacy transport telemetry panel
  from the Diagnostics screen. It now shows the **Native media device
  catalogue** populated from `MediaDeviceCatalog` (ALSA/V4L2/X11/NDI/Chrome
  runtime probes with explicit unavailable states).
- **Header status uses the real BroadcastEngine:** the app header no longer
  falls back to the legacy Phase 1 simulated session state; it reports the
  Phase 4/5 streaming/recording engine state (`Streaming`, `Recording`,
  `Starting`, `Stopping`, `Broadcast error`, `Idle`).
- **Legacy compatibility helpers retained only for tests/headless `--check`:**
  the Phase 1 transport/session APIs and `MockDeviceCatalog` remain in the core
  crate for regression contracts, explicitly labelled test-only compatibility
  APIs and not surfaced as operator state. Existing `--check` coverage of those
  contracts is preserved.
- **Legacy Electron data path:** read-only importer (`--import-legacy`) remains
  the only Electron data integration; it never launches Electron or writes the
  source tree and redacts stream keys.

## 2. Update mechanism

- New offline-safe `app/src/update.rs` checks a JSON update manifest
  (`version`, `notes`, optional `url`, optional `published_at`) against the
  running package version using numeric semantic-version comparison.
- Manifest resolution order: `LIVEPSALM_UPDATE_MANIFEST` environment variable,
  otherwise `update.json` beside the active `config.toml`. The check never
  downloads or executes code automatically; installers/packages remain
  responsible for authenticated delivery.
- UI:
  - **Settings → System → Updates** shows current version, manifest path,
    status and a **Check for updates** button.
  - **More → Updates** runs the same check from the header menu and reports via
    the standard operator notice.
- CLI: `broadcast-native --check-update [manifest-path]` prints the result.
- Packaging ships `update-manifest.example.json` in the docs directory.

## 3. Production verification and soak gates

- New `tests/phase7_production_readiness_tests.rs` (**3 passed**):
  1. **Compositor soak/performance sample:** 60 consecutive 640×360 Programme
     frames through the authoritative CPU compositor with dimension/pixel
     validation, rolling digest and throughput reporting (bounded timeout).
  2. **Dependency audit gate:** asserts no Slint/Electron/Tauri/WebView/CEF
     dependency appears in root/app manifests or lockfile, and asserts
     GPUI/tiny-skia remain present.
  3. **Packaging/update gate:** validates the installer script contains the
     Phase 6/7 docs, update-manifest example, `.deb` builder and self-extracting
     payload marker; parses the example update manifest JSON.
- New `app/src/update.rs` unit test covers version comparison (`v` prefix,
  pre-release), available/up-to-date manifests, invalid JSON/version errors and
  summary text.
- Existing suites re-run for regression: core library (63), Phase 4 Studio (2),
  Phase 5 network (3), Phase 6 network/media (5), app workspace tests (14) plus
  content/legacy-import suites.
- GUI smoke: Network settings/vault/audit/NDI/capabilities verified under Xvfb
  with evidence in `docs/phase6-network-evidence/`; Diagnostics cleanup and
  Settings Updates panel compile and run through the same GPUI build.

## 4. Installer / portable packaging

`packaging/build_installers.sh` produces the Linux x86_64 distribution set:

- `.deb` (system install with runtime dependency declarations),
- self-extracting `.run` installer (`--prefix DIR`, `--system`, `--uninstall`,
  `--yes`),
- portable `.tar.gz`.

The payload includes the binary, desktop entry, icon, README, Phase 3–7
documentation, `Caddyfile.example` for TLS-proxy deployment and
`update-manifest.example.json`. The `.deb` description now reflects Phase 4–6
capabilities (streaming/recording, network displays/remote control, NDI receive,
credential vault/audit, update check). `SHA256SUMS` is regenerated alongside the
artifacts.

## 5. Parity sign-off and explicit boundaries

| Area | Sign-off status |
| --- | --- |
| Native operator shell, five-region layout, six-tab library, service/preview/programme/broadcast monitors | Verified Linux Xvfb; GPUI |
| Songs/Bible/presentations/services/themes/Slide Settings/print-preview export | Verified tests + Xvfb; 14-entry Electron manifest set preinstalled offline (12 English + 2 Swahili, NKJV default), licence-gated export; media vault/backgrounds/transport parity |
| Presentation/scene editors, unified Studio/Scene Programme pipeline | Verified tests + Xvfb; 14 renderer tests + coordinator tests |
| Audio/ALSA/V4L2/media-file/live renderer/recording/streaming | Verified on this Linux host with real FFmpeg/ALSA/V4L2/X11/network paths |
| Network displays, remote API v5, discovery, credential vault/rotation/audit, NDI receive settings, capability states | Verified; Phase 5/6 tests + Xvfb evidence |
| Windows/macOS media backends, WASAPI/Media Foundation/WGC | **Unverified here** — capability states report unavailable; requires Windows runtime validation |
| Public internet delivery, WebRTC/TURN, in-app TLS termination | **Deferred** — documented external TLS reverse proxy/tunnel; no public host/TLS cert on this isolated host |
| Physical NDI device/SDK matrix, NDI send/output | **Unverified/deferred** — receive validated with in-process NDI sender; capability matrix marks send unavailable |
| Native Wayland/PipeWire capture, Browser audio capture | **Deferred** — X11/XWayland capture verified; capability matrix reports Wayland/Browser audio unavailable |
| Operator MFA/keyring encryption/external SIEM | **Future security hardening** — local owner-only vault/rotation/audit complete |
| Installer packages | Scripts and payload metadata verified; release rebuild/install check requires optimized release binary build |

No critical feature is silently omitted: each unverified/deferred item above is
also documented in `docs/PHASE6_NETWORK_EXTERNAL_MEDIA.md` and the Phase 0
feature-parity matrix.
