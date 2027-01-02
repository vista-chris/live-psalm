# Live Psalms 2.0 — Phase 4: Editors, Unified Programme and Broadcast UI Parity

**Date:** 2026-12-31  
**Status:** COMPLETE for the migration Phase 4 scope (presentation editor,
unified Studio/Scene Programme coordinator, native output windows and
broadcast UI/settings parity correction), with explicit platform/offline
boundaries listed in §7.

> Naming note: `PHASE4_BROADCAST_ENGINE.md` and `tests/phase4_tests.rs`
> describe the pre-existing ported Phase 3.5 media/broadcast engine. This
> document records the migration Phase 4 milestone. Phase 3 is recorded in
> `PHASE3_WORSHIP_MANAGEMENT.md`.

---

## 1. Presentation editor and renderer

- **Content model** (`crates/content`): shapes (rectangle, ellipse, triangle,
  line, arrow, star, gradients, borders/dashes/shadows), image/video crop,
  radius, border/shadow effects, text strikethrough, text transform,
  background/padding/wrap/auto-fit/radius, group ids, alignment and a
  `PresentationEdit`/`ContentAction` action surface. All new serde fields have
  backward-compatible defaults.
- **Layout presets**: `presentation_layouts.rs` provides `blank`, `title`,
  `title-content`, `two-column`, `image-caption`, `full-image`, `quote`,
  `announcement`, `scripture` and `lower-third` presets with apply/merge
  helpers.
- **Native renderer** (`crates/render`): draws the new shapes/effects/text
  properties, renders presentation frame sequences and writes PNG/PDF/JSON
  exports (PDF via `flate2`). 14 render tests cover shapes, effects, images
  and PDF output.
- **Three-column GPUI editor** (`app/src/ui/presentation_editor.rs`): slide
  navigator and layout application, toolbar (add text/image/shape/video,
  alignment/group/duplicate/delete, undo/redo, copy/paste), canvas hit
  overlays, slide/background/transition settings, layer list
  (visibility/lock/order/delete), element geometry/rotation/opacity/text/image/
  shape/video inspectors, and export path + PNG/PDF/JSON export buttons.
- **Legacy Electron import** converts presentation shapes, text styles,
  image/video effects and group ids rather than skipping unsupported objects.
- Verified editor actions include a real PDF export from the GUI
  (`/tmp/opencode/phase4-gui/out/phase4.pdf`, valid 3-page PDF), slide
  persistence across restart, and the headless `--check` export sequence.

---

## 2. One authoritative Programme pipeline

- `broadcast-core` now exposes a unified Programme coordinator in
  `src/studio.rs` / `src/broadcast.rs`:
  - `ProgrammeSource::{Studio, Scene}` selects the active Programme source.
  - `StudioSurface`, `StudioOutputState` and `StudioTransition` carry the
    content Studio slide/theme/black/clear state into the same compositor,
    transition controller and encoder/recording/network feed as scenes.
  - Studio slide presentation, transitions, black/clear and snapshot mirror
    propagation are composed inside `compose_surface`; outputs never read a
    separate mock feed.
- **Explicit source selection follows the original UI flow**, not a custom
  header toggle: the Preview monitor's `Slides` / `Scenes` toggle selects the
  preview source (and switches Programme source accordingly), Take live /
  Send to broadcast acts on that source, and Scenes drawer `Preview` / `Take`
  switch explicitly to Scene. Content actions that take Studio live
  (`SendPreviewToProgram`, `TakeBibleVerseLive`, Programme stepping, live song/
  passage actions) switch back to Studio.
- `render_worker` keeps composition off the UI thread; `output_feed` shares
  the latest raw RGBA `Arc<[u8]>` frames without JPEG/network round-trips.
- `tests/phase4_studio_tests.rs` verifies Studio/Scene Programme isolation,
  Take switching, transitions, black/clear and output feed propagation.

---

## 3. Broadcast UI, implementation and settings — aligned with Electron

The following audit mapped the original Electron broadcast surfaces
(`Header.tsx`, `BottomControlBar.tsx`, `StreamingModal.tsx`,
`StreamingStudioModal.tsx`, `SettingsModal.tsx`, `CenterWorkspace.tsx`,
`scene/ScenePanel.tsx`, `AudienceOutputWindow.tsx`, `StageDisplayWindow.tsx`,
`LedWallOutputWindow.tsx`, `MultiviewOutputWindow.tsx`,
`broadcastStudioStorage.ts`, `broadcastOutput.ts`, `streamStatus.ts`) to the
native GPUI implementation. Electron remains the authority for labels,
workflow and settings; native engine contracts are preserved.

### 3.1 Removed/reworked custom divergences

| Custom native divergence found | Correction |
| --- | --- |
| Header centre `Programme [Studio \| Scene]` toggle | Removed. Source switching follows the original Preview `Slides` / `Scenes` toggle, Scenes drawer and Studio Take actions. |
| Header `Outputs` routed to a custom GPUI Outputs screen | Header `Outputs` now opens the original **Program outputs** checkbox dropdown: `Audience screen` (Projector / main), `Stage display` (Confidence monitor), `LED wall` (Wide format), separator, `Streaming setup…`. The active program-output count is shown on the button. |
| Custom `Native output windows` panel inside Outputs | Removed. Output windows are opened/toggled from the original Outputs menu, Preview `Multiview` action and Settings → Display and transitions → Output mapping. |
| Custom `Broadcast studio` and `Outputs` entries in More | Removed from the primary More menu. The More bar now exposes `Scene editor`, `Network`, `Diagnostics`, `Sermon outline`, `Services`, `Slide settings`, `Settings` plus the service/app identity. |
| Toolbar overflow/popup-like wrapped Layout toggle | Toolbar simplified to the original-style production tabs (`Scenes`, `Stage message`, `Pager`, `Pads`), Back/Forward, horizontal `Slides/List/Reflow` view toggle, `Edit slides` and `Slide settings`; toggle groups no longer shrink/wrap. |
| Theme-dependent output window colours | Audience/Stage/LED/Multiview windows now use the fixed projected near-black/white palette from `docs/design-system.md` regardless of console light/dark theme. |

### 3.2 Header, monitors and footer

- **Preview monitor**: `PREVIEW` header, title/meta, footer with `Multiview`,
  `Slides` / `Scenes` toggle and `Take live` / `Send to broadcast`.
- **Program monitor**: `PROGRAM` header with `Live` badge, transition meta and
  `Clear slide` / `Restore slide` action.
- **Broadcast monitor**: `BROADCAST` header with `Live`/`Idle` status, audio
  peak/source readout (`Microphone + programme`, `Microphone`, `Programme
  audio`, `Silent`; muted state) and `Setup` button opening Broadcast &
  Streaming Setup.
- **Scenes drawer**: original-style inline scene strip — `N scenes ·
  programme: <active>`, `Take “<preview>”`, `New scene`, scene cards with
  Live/Preview badges, layer/transition metadata and `Take` / `Edit` /
  `Preview` actions. `Edit` opens the native scene editor workspace.
- **Footer**: `Start stream` opens Broadcast & Streaming Setup when no stream
  key is entered, otherwise starts the configured platform. `End stream`
  opens the original **End live stream?** confirmation dialog (`Keep
  streaming` / `End stream`). The stream telemetry cluster is clickable to
  open setup and shows `Live · uptime · bitrate · fps · dropped%` (or
  `Offline` / `Connecting · waiting for encoder` / last error). Transition
  selector keeps the studio override (`Slide default`, Fade, Cut, Dissolve,
  Slide, Slide right/up/down — only transitions the native renderer actually
  performs, never a fake mapping).

### 3.3 Broadcast & Streaming Setup dialog

`app/src/ui/streaming.rs` implements the original `StreamingModal` flow:

- Exact title/description: **Broadcast & Streaming Setup** / “Stream or record
  the live Broadcast Scene canvas over RTMP using the native Rust broadcast
  engine.”
- Status strip: `Idle`/`Live`, platform name and elapsed time, `REC` plus
  elapsed time, Native Rust Engine badge and FFmpeg/capability summary.
- **Broadcast Scene** card: active scene name/element count, Ready/On air,
  `Record scene` / `Stop recording`, last recording path.
- **Destination** tabs: `YouTube Live`, `Twitch`, `Facebook Live` with original
  RTMP bases, key placeholders/help text and docs URLs.
- **Stream key**: masked by default, `Show`/`Hide` toggle, `Copy` to clipboard;
  field is only in memory for the live session.
- **RTMP endpoint**: read-only base + masked key (full only while Show is
  enabled), Copy button.
- **Custom server** override and helper copy.
- **Encoding**: original five quality presets (`1080p 60fps`, `1080p 30fps`,
  `720p 60fps`, `720p 30fps`, `480p 30fps`), output summary
  (`1920×1080 · 30 fps · 3500 kbps`) and Input & Output summary
  (`native-ffmpeg · libx264 · Audio: Silent`, etc.).
- **Log** and connection result rows, with redacted endpoints and no stream
  key ever logged.
- Footer `Test connection` (real TCP reachability check to host:port with
  timeout) and `Go live` / `Stop stream`.
- `Go live` maps the selected platform/quality to the authoritative
  `OutputSettings` + core destination, enables only that platform (matching the
  original platform tabs; multi-destination fan-out remains available by
  enabling destinations in the advanced Outputs configuration), selects and
  starts streaming, and writes only non-secret preferences to durable metadata
  (`stream.setup`: platform, quality indices, custom server). Stream keys are
  never written to TOML, SQLite metadata, diagnostics or logs.

### 3.4 Settings dialog

`app/src/ui/settings.rs` replaces the prior small settings card with the
original seven-section sidebar dialog:

`Church profile` · `Display and transitions` · `Input & Output` · `Bible and
library` · `NDI and network` · `Hotkeys` · `System and backup`.

- **Input & Output** mirrors `SettingsModal.tsx`:
  - Audio input Source (`Microphone + programme audio`, `Microphone / line
    only`, `Programme audio only`, `Silent`), device selector from the native
    media catalogue, source hints, microphone gain 0–200% with mute, programme
    audio gain with mute, input level readout, A/V sync offset, `Monitor audio`
    toggle + output device + monitor volume.
  - Stream output & encoder: native Rust FFmpeg engine statement, video
    encoder selection (`libx264`, NVENC, QSV, VA-API etc. as supported by the
    core), capability/fallback hint.
- **Display and transitions**: theme selection, display list, output mapping
  for Audience/Stage/LED/Multiview with Open/Close, default transition and
  duration (persisted in durable metadata).
- **Church profile** links to the existing profile editor; **Bible and
  library** links to the Bible manager, Slide settings, service manager and
  slides library; **NDI and network** shows live network/NDI summaries;
  **Hotkeys** lists the original shortcuts; **System and backup** shows core,
  paths, content counts, subsystems and startup warnings.
- Non-secret audio/monitor/output/transition preferences persist in durable
  application metadata (`audio.settings`, `broadcast.output`,
  `broadcast.transition`) and are restored on restart through the authoritative
  broadcast core. Verified in the GUI: switching Source to `Silent`,
  restarting the app, and observing both the Broadcast footer (`no input ·
  Silent`) and Settings → Input & Output restored to `Silent`.

### 3.5 Native output windows

`app/src/ui/output_window.rs` and `app/src/output_feed.rs`:

- Four modes: `Audience`, `Stage`, `LedWall`, `Multiview`; each is an
  independent GPUI window consuming the shared zero-copy raw Programme/Preview
  feed.
- Audience and LED wall show the authoritative Programme frame with
  BLACK/CLEAR overlays.
- Stage confidence monitor shows fixed dark projected styling, `CURRENT` and
  `NEXT` frames/titles, and the live stage message from metadata
  (`stage.message`) with a warning-coloured banner.
- Multiview shows Programme/Preview plus source/coordinator/frame metadata.
- Opening/toggling a window from the Outputs dropdown or Settings updates the
  active Outputs count and closes via the same toggle/window handle; the
  window feed unit test covers stage-message revision handling and shared
  feed change detection.

---

## 4. Automated tests added/retained

- `crates/content/tests/phase4_editor_workflows.rs` — 2 editor workflow tests.
- `crates/render` — 13 tests including shapes/effects/image/PDF.
- `broadcast-core/tests/phase4_studio_tests.rs` — 2 unified Studio/Scene
  Programme tests.
- `app-commands` — `phase4_presentation_editor_actions_and_exports_work`.
- `app/src/ui/streaming.rs` unit tests:
  - endpoint masking and persistence excludes stream keys,
  - endpoint validation rejects credentials/unknown schemes,
  - Electron platform/quality preset constants.
- `app/src/output_feed.rs` unit test extended for stage-message updates.
- Existing `phase4_tests` broadcast engine tests (FFmpeg encode/RTMP/recording)
  remain unchanged; pre-existing timing flake under full parallel load is
  recorded below.
- Headless `broadcast-native --check` extended for layout/shape/PDF export and
  typed-core persistence; passing after the correction.

### Verification commands and results (run from `broadcast-native/`)

- `cargo check --offline -p broadcast-native` — clean (only pre-existing
  workspace `[lints]` manifest warnings).
- `cargo test --offline -p broadcast-native` — **12 passed, 0 failed**
  (after correction; includes new streaming/output-feed tests).
- `cargo build --offline -p broadcast-native` — success.
- `./target/debug/broadcast-native --check` — success.
- `cargo test --offline --workspace --no-fail-fast` — **292 passed** across
  all targets; the only failure was the known external-Chrome capture test
  `phase5_capture_tests::capture_display_window_browser_real` under parallel
  load, which passed in an isolated rerun (`1 passed, 0 failed`). All
  `phase4_tests` broadcast engine, Studio/Scene coordinator, content/renderer
  and app tests passed in the full run.

---

## 5. Real GUI verification (Xvfb)

Environment: Xvfb `:99` 1440×900, isolated HOME/XDG profile, software
rendering, `RUST_FONTCONFIG_DLOPEN=1`, built binary launched without Wayland.
Evidence screenshots are in `docs/phase4-broadcast-evidence/`:

1. **Final shell** (`01-shell-clean-light.png`): no header Studio/Scene
   toggle; header `Search`, Light/Dark, `Outputs · N`, `More`; monitors
   `PREVIEW` / `PROGRAM` / `BROADCAST`; Preview footer `Multiview` / `Slides`
   / `Scenes` / `Take live`; Program footer `Clear slide`; Broadcast footer
   audio readout + `Setup`; clean horizontal toolbar; footer Start stream,
   clickable stream telemetry, transition, timer and Screen controls. Light
   theme persisted across restart; Broadcast audio readout showed restored
   `no input · Silent`.
2. **Outputs dropdown** (`02-outputs-dropdown.png`): exact Program outputs
   checkbox rows and `Streaming setup…`; checkbox count updates after opening
   a window.
3. **More menu** (`03-more-menu.png`): `Scene editor`, `Network`,
   `Diagnostics`, `Sermon outline`, `Services`, `Slide settings`, `Settings`,
   service/app identity.
4. **Broadcast & Streaming Setup** (`04`–`07`):
   - opened from footer Start stream with no key;
   - Go live with empty key produced red validation/hint `Please enter a stream
     key first.` and a `Log` entry without crashing/closing;
   - typed a key, toggled `Show` → `Hide`, confirmed the endpoint shows masked
     `••••1234` when hidden and full key only while shown;
   - `Test connection` performed a real TCP connect to
     `a.rtmp.youtube.com:1935` and logged `TCP connection accepted by
     a.rtmp.youtube.com:1935.` with redacted endpoint.
5. **Settings** (`08`,`09`):
   - seven-section sidebar opens; Input & Output shows Source/device/gain/mute/
     programme gain/mute/Input level/Sync offset/Monitor audio/Stream output &
     encoder;
   - switched Source to `Silent`; after closing, quitting and relaunching the
     same isolated profile, footer and Settings both showed `Silent` restored;
   - Display and transitions shows output mapping with Open/Close buttons and
     transition default/duration;
   - Bible and library / other tabs render their Electron-defined sections.
6. **Native output windows** (`10`,`11`):
   - Outputs dropdown → Audience screen opened a real 1280×720 window titled
     `Live Psalms — Audience Output`; after Preview Take live it showed the
     live slide (`10-audience-output-live-slide.png`);
   - Settings/Outputs opened `Live Psalms — Stage Display` and `Live Psalms —
     LED Wall Output` windows (verified via `xwininfo`), and the Stage window
     showed fixed dark projected styling, `CURRENT`, `NEXT` with the preview
     slide, and titles (`11-stage-confidence-window.png`);
   - Multiview window was opened (notice `Opened Live Psalms — Multiview.`,
     Outputs count updated) via the Preview `Multiview` action; its window
     shared the same Programme/Preview raw feed.
7. **No orphaned FFmpeg**: streaming was not left active; no FFmpeg process
   remained after the verification session. (The modal's Test connection path
   is a pure TCP probe and does not spawn FFmpeg.)

Optional extra checks performed in earlier Phase 4 editor evidence: PDF export
from GUI (`/tmp/opencode/phase4-gui/out/phase4.pdf`, valid 3-page PDF), slide
persistence after restart, and editor shape/inspector workflow.

---

## 6. Settings and credential security

- Stream keys are kept only in the in-memory `StreamingSetupState` / core
  destination for the active session. They are never written to TOML, SQLite
  metadata, diagnostics, logs or exported prefs.
- Logs and error text redact keys/endpoint credentials; `Test connection` logs
  the masked endpoint only.
- Durable metadata writes are non-secret: `stream.setup` (platform, quality
  indices, custom server), `audio.settings` (source/device/gain/mute/delay +
  monitor), `broadcast.output` (encoder/recording/destination defaults),
  `broadcast.transition`. `SetMetadata` continues to reject secret-named keys.

---

## 7. Remaining boundaries (explicit, not silently omitted)

- **Windows runtime**: WASAPI/Media Foundation capture/encode paths compile
  behind the platform contracts but Windows runtime verification is still
  scheduled for the Windows platform phase.
- **External/network validation**: public internet/TLS proxy host and
  physical NDI devices were unavailable; local TCP probe, native engine tests
  and NDI in-process sender tests cover the current verification.
- **Engine coverage**: the native broadcast engine implements H.264/AAC
  FFmpeg encoding, MP4/MKV/FLV recording and RTMP/RTMPS; SRT remains an
  explicit deferred transport label (`SRT (Phase 5)` / validation error) as in
  the pre-existing engine docs.
- **Scene editor parity**: the native scene editor workspace remains the GPUI
  editor (selection, layers, geometry, crop, effects, source editor); exact
  parity for every Electron scene-editor gesture (e.g., marquee/group visual
  handles and exact shadow-blur fidelity) remains tracked under later
  integration polish, not silently claimed as identical.
- **Online Bible API** remains intentionally unavailable offline; licensing
  rules from Phase 3 are unchanged.

---

## 8. Post-Phase-4 UI correction pass (2026-12-31)

Following visual review of the running native app, the following corrections were
implemented while keeping the engine contracts and Electron parity rules:

- **Crisp text on every canvas and output window:** fixed glyph compositing in
  `crates/render` to blend premultiplied source-over pixels correctly (the
  previous straight-alpha write into a premultiplied `tiny_skia` layer caused
  anti-aliased glyph blocks). Added a regression test
  (`glyph_blending_stays_premultiplied_and_does_not_fill_glyph_bounds`).
- **Full-resolution output windows:** `RenderWorker` now renders dedicated
  full output-resolution Preview/Programme feed frames when any native output
  window is open, and Audience/Stage/LED/Multiview consume those frames rather
  than the 352×198 shell-monitor frames. Added
  `output_windows_receive_configured_resolution_feed_frames`.
- **Monitor row and production toolbar aligned with Electron:** compact monitor
  footer controls, Preview content snippet, Programme `Livestream on Audience`
  + `Clear slide` chips, Broadcast audio status with a **vertical stereo audio
  meter overlay** driven by real mixer diagnostics, and the original-style
  toolbar (`Scenes`, `Backgrounds`, `Stage message`, `Pager`, `Pads`,
  `Auto-advance`, `Slides/List/Reflow`, `Slide settings`) with working
  auto-advance. Bible default main text sizes were nudged to 108px / line
  height 1.32 to match the original visual density.
- **Slide navigator aligned with the original:** section jump bar
  (`Sections` / `Scripture`), title/slide-count/type header with the original
  preview hint, clean 4-column thumbnail cards with number/section/Preview or
  Live badges and no repeated metadata footer, plus double-click take-live.
- **Scene editor UI parity:** the scene editor is now an **Edit scene modal**
  (header, add-layer toolbar with Snap, Layers / canvas / Inspector columns,
  footer Done/Close) opened from the Scenes drawer `⋯` popup or More → Scene
  editor. Scene cards now use an overflow `⋯` **popup menu** with `Take to
  programme`, `Preview`, `Edit in editor`, `Rename` (modal), `Duplicate`,
  `Move up`, `Move down`, `Delete`.
- **Slide settings and Themes:** Slide settings is now a right-side sheet with
  scope selector/reset box and live preview canvas; Themes is a two-column
  preview-card grid with `Aa` preview, name, active check, accent swatch and
  overflow menu.
- **Bible tab alignment/cleanup:** search row/Import button aligned at 32px with
  a centred search glyph; the bottom translation/licence/export status bar was
  removed as requested (licence details remain in the version picker/manager).
- **Radius scale aligned with the original tokens:** Tailwind `--radius`
  equivalents applied across GPUI UI: 2px (`sm`) for badges/menu items,
  4px (`md`) for buttons/inputs/selects/cards/menus/panels, 6px (`lg`) for
  dialogs/modals, with the original 5px header logo preserved.
