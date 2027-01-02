# Live Psalms 2.0 — Phase 0 Feature-Parity Matrix

**Date:** 2026-12-30  
**Legend:** **Verified** = implemented in code with tests/validation; **Partial** =
usable subset or backend without complete UI/runtime parity; **Missing** = no
implementation; **Excluded** = deliberately out of product scope; **External** =
requires external runtime/tool (must report unavailable if absent).

Columns: **Electron main** = latest `main` (`e06eada`, 1.5.39); **Rust 3.5** =
`phase-3.5-production-parity` (`02d7e65`, Slint); **GPUI native** = untracked
`broadcast-native/` Phases 1–5. Migration action is the target plan.

| Area / feature | Electron main | Rust 3.5 | GPUI native | Migration action / gap |
| --- | --- | --- | --- | --- |
| **Shell & layout** | Header 48px, 300px six-tab library, 3-monitor centre, 292px Service, 56px production bar; 1400×900/min 1024×700 | Restored Slint shell; 155 tests; visual audits done | GPUI broadcast workspace (1440×900) with Broadcast/Editor/Outputs/Network/Diagnostics; **not** original five-region shell | Port/replace app UI with original five-region GPUI shell; use original tokens/fonts/assets; remove Slint |
| **Header** | Logo/name/service identity/save status/clock/search/Outputs/More/update | Slint header restored; update/engine controls partly unavailable | Minimal brand/tabs/phase/status | Implement full header controls, search/command, menus, update hook |
| **Dark/light theme, Inter, design tokens** | Original tokens/themes/inter/typography | Exact tokens + bundled Inter/OFL, light/dark | Dark-only shadcn-like tokens | Port exact dark/light semantic tokens, Inter, radii/spacing/hairlines; keep form control behavior |
| **Songs library/editor** | Create/search/edit/delete/rename/import/export; lyrics section parser/shortcuts; add/go-live; role usage | Core + SQLite + UI flows; parser/arrangements; no live draft preview; tests | Missing | Port content/song domain + editor; preserve parser semantics; add tests; close preview gap |
| **Bible library** | 14 bundled translations in inspected main manifest + custom/API; parallel, search, whole chapter/ranges, preview/add/go-live, import | Core library with 5 bundled public-domain texts (ASV, BSB, Darby, YLT, Tyndale 1537), parallel/search/licence import/export; UI workflows; gaps in 30-translation request | Missing | Audit actual manifest/licensing (14 vs requested 30); package redistributable only; import/export custom; native search/parallel/whole chapter UI |
| **Presentation library** | Create/search/duplicate/rename/delete/open/autosave/recent/add/import/export | Core + SQLite + UI flows; JSON export/import path UI; tests | Missing | Port content/presentation; add recent docs; verify save-as/immutability of service snapshots |
| **Presentation editor** | Slides add/delete/duplicate/reorder/multi-select; text/image/shape/video; background/layout; geometry/rotate/align/z-order/group/lock/visibility/crop/border/radius/shadow; typography; clipboard/undo/redo/shortcuts; transitions/notes; export PNG/PDF/JSON | Core text/image/video ref, basic inspector; no shapes/layout presets/crop/border/radius inspector; no PDF/PNG export UI parity | Missing | Port content/editor/render; extend model/renderer/UI to cover all original objects/inspector; export PNG/PDF/JSON; fixture tests against original JSON |
| **Slide Settings & themes** | Separate scoped sheet (all/Bible/songs), typography/background/colors/bands/scrim/blur/shadow/overrides/reset; line-height latest | Dedicated model/UI sheet, scoped overrides/reset/line-height; tests | Missing | Port content/slide_settings + themes UI; add native theme controls fully |
| **Service management** | Create/edit/delete/services, templates, scheduling, notes/item notes, sections/songs/Bible/presentations/media/prayer/countdown/benediction, reorder/move/duplicate/remove, expand, launch | Core service/templates/items/ordering/notes/launch; UI wiring; scheduling/templates mostly covered; no service-package legacy `.worshipflow` import | Missing | Port service/library UI; add missing scheduling/templates; preserve relationships stable IDs; service workflow tests |
| **Medium/media library, ticker, fonts, profile, sermon, pager, pads, auto-advance, emergency, search, settings, backup/restore/project import/export/hotkeys** | Implemented across React/Electron services/localStorage/IndexedDB; broadcast studio modal/settings | Partial: profile/theme/slide settings/settings modal; ticker/media placeholders; font upload missing; sermon modal/local countdown; project file paths; backup not Electron import | Partial in native: templates? media file playback/camera/audio; no library/ticker/fonts/profile/search/settings/backup | Phase 2–3: inventory each; port domain/store; implement GPUI screens/dialogs; native file dialogs; read-only Electron importer |
| **Preview/Program studio** | Independent Preview/Program slides, transitions, emergency states (black/clear/logo/freeze/stop media), stage/audience/LED, multiview | Core PreviewProgram independent, transitions, black/clear/restore, output plans, native Slint monitors; emergency incomplete, output UI limited | Scene Preview/Programme compositor with transitions; broadcast monitor is legacy mock; no service/slide runtime | Unified ProgrammeCoordinator; reconcile presentation vs scene Programmes; complete emergency/transition/output UI; tests |
| **Presentation/scene native renderer** | Chromium DOM + modern native C/WIC/D2D/D3D11 projector textures/raw textures; fonts/shadows/gradients/crop/clip/rounded; WebCodecs raw readback | tiny-skia/ab_glyph/fontdb slide/stage/transition/output renderer; fonts; tests | CPU software scene compositor, image/text/shape/video/media/capture/browser/NDI frames, transitions | Reconcile renderers; keep GPUI out of rendering path; port presentation renderer + integrate scene compositor into one authoritative Programme output; native shared raw frames to local outputs |
| **Scene system** | Latest scene architecture: scene editor, layers/source properties, nested scenes, activation, cycle protection, previews, crop/flip/filters/rounded, multiview, PGM/PVW | Phase 3.5 scene UI/Slint scaffolding only; scene engine/phase4 sources absent | Real scene engine/model/activation/editor, CPU compositor, transitions, nested scenes depth3/cycle, source lifecycle, captures, 4/5 view |
| **Audio engine** | OBS-style mic/programme mixer, audio graph, monitor out, drift/retime, scene track/audio monitor, meters, sync offset | Phase 3.5: no audio device/mixer engine; content only | Real ALSA capture/monitor, 10ms lock-free mixer, gain/mute/modes/delay/limiter/meters, media file audio, NDI audio into mixer; diagnostics | Keep broadcast-core audio authority; add Windows backend/capability; map newer Electron audio graph/monitor/drift parity; tests |
| **Video/camera/media** | Latest camera Media Foundation, desktop/window capture, browser sources, NDI raw, local video decode, shared textures, source recovery | No media engine (later phase) | Real V4L2 cameras, FFmpeg local media playback, X11 display/window capture, headless Chrome browser source, NDI video, shared frame store/diagnostics | Add Windows camera/capture/browser paths; align latest Electron source settings/retry/crop/rounded; keep shared frame store/no copies |
| **Streaming/encoding/recording** | FFmpeg discovery/probing/encoder selection (OBS defaults), WebCodecs H.264/AAC/MPEG-TS, bounded transport, keyframe/recovery/ABR, RTMP/RTMPS/providers, recording, diagnostics, graceful session | Not implemented (Phase 4 deferred, disabled UI) | Real supervised FFmpeg H.264/AAC, FLV profile fan-out, RTMP/RTMPS, provider presets/platforms, retry/reconnect/auth classification, ABR restart, MP4/MKV/FLV recording, ffprobe validation, diagnostics | Reconcile latest Electron encoder/audio/transport/recovery semantics into native supervisor/command layer; add tests; keep one broadcast session manager/output; provider credentials external |
| **Network outputs LAN/internet** | Electron HTTP server, SSE hub bounded/coalesced, MJPEG shared program feed, tokens/roles/expiry/revoke/rate limit, display links, remote control relay, raw mirror feed over IPC, display mirror mode | Not implemented (Phase 3.5 UI disabled) | Real Tokio HTTP server, audience/LED MJPEG + stage SSE, scoped tokens/revoke/expiry, mDNS, operator API v5, client stats/disconnect, rate/client limits, FFmpeg MJPEG workers; internet via documented TLS proxy | Port into unified app core/commands/UI; integrate display link/token regeneration UI, raw mirror local path; test multi-client/isolation/reconnect |
| **Audience/Stage/LED/Multiview outputs** | Electron windows + native projectors + standalone multiview; Stage layout current/next/notes/countdown/cue; LED wall; display hotplug | OutputManager Audience/Stage plans, native Slint output windows, X11/Windows display enumeration/recovery; no LED role/per-display chooser | Network Audience/Stage/LED pages, X11 capture; native GPUI output windows absent except network pages; multiview absent | Unify OutputManager roles; native GPUI display windows/display chooser/fullscreen/hotplug/recovery; stage parity; LED dimensions; multiview; share Programme feed |
| **NDI** | Native C NDI receiver via NDI 6 runtime: discovery/enumeration/selection, video formats/downscale/framesync/settings, raw RGBA path, audio, recovery/diagnostics | Not implemented | Rust dynamic NDI 6 runtime: discovery, receive RGBA/UYVY, audio FLTP→48k stereo into mixer, recovery/retry, UI/diagnostics; validated with in-process sender | Add Windows/runtime path support/config UI parity (source settings/downscale/bandwidth/latency); physical-device validation; keep receive only unless send required |
| **OBS integration** | Removed in `3bd5e9f` | Residual OBS view/icon/settings UI from older Slint; not functional | Absent | Excluded: remove residual Slint OBS files/UI/config/tests; audit grep gate |
| **Storage/config** | localStorage/IndexedDB/media vault/font vault/app settings/presentations/studio data | SQLite v1 sessions/v2 content documents, checksummed migrations/backups/session journal; TOML config versioned/atomic/quarantine/backups; live-psalm-project v1 | No SQLite/TOML; serde config in memory; temp FIFO/state only | Port storage/config; add broadcast/network/scene schemas; keep backward compatibility/migrations |
| **Legacy Electron import/backup** | Source data formats | Missing | Missing | Phase 2 safe read-only importer/font/media vault/IDB/localStorage; versioned idempotent resumable; never delete Electron data; project format support |
| **Platform Windows/Linux** | Win/Linux Electron + C native engines (WGC/MF/D3D11/WIC/FemtoVG/etc.) | Linux/Windows dirs/displays/window/notification contracts; Windows GNU check/PE build; no native Windows runtime test | Linux ALSA/V4L2/X11/process groups; release Linux packages; explicit Linux errors elsewhere; no Windows runtime verification | Capability matrix; Windows audio/capture/network/process/display implementations; compile+test both; only claim verified runtime |
| **Testing/verification** | Vitest/Electron/native tests, soak scripts, documentation | 155 tests; clippy/fmt/no-browser; Slint Xvfb smoke; Windows GNU cross-build | 115 tests (Phase 1–5), real FFmpeg/RTMP/RTMPS/recording/network/X11 capture/Chrome/NDI sender, GUI QA; Linux package install test | Unified parity test suite; screenshot/UI parity; workflow end-to-end; migration tests; Windows tests; long soak/perf; regression gates |
| **No browser/WebView runtime** | Electron/Chromium (legacy only) | Slint native, no browser deps | GPUI native; headless Chrome only optional external Browser capture source | Final binary must have no Slint/Electron/WebView/Tauri; Browser source remains explicit optional external capture backend |

## Current status summary by acceptance criterion

| Acceptance criterion | Current status | Required work |
| --- | --- | --- |
| Entire app runs Rust+GPUI | **Partial**: GPUI broadcast workspace exists; content app is Slint branch | Consolidate into one GPUI app; port content crates; remove Slint |
| Original interface/workflows preserved | **Partial**: Slint branch has fidelity audit; GPUI workspace differs | GPUI rebuild of five-region shell and all screens/dialogs |
| Songs/Bible/presentations/services work | **Partial**: Rust 3.5 core/UI mostly works; GPUI lacks them | Port/complete GPUI workflows + tests |
| Presentation/scene editors | **Partial/Missing**: Slint presentation editor basic; GPUI scene editor exists; both incomplete vs legacy | Complete presentation editor features; unify scene/slide Programme architecture |
| Preview/Programme independent | **Partial**: both branches have independent models, but differently | Unified runtime + tests + UI |
| Native rendering | **Partial**: both have native renderers with different scopes | One authoritative Programme pipeline; port presentation renderer features |
| Audio/video sources | **Partial**: GPUI Linux real engine; Slint branch none; Electron latest has more | Merge audio/visual engines; Windows support; parity features |
| Streaming/recording | **Verified in GPUI Linux** (Phase 4); Slint missing | Integrate into consolidated core/UI; reconcile newest Electron semantics |
| Network outputs | **Verified in GPUI Linux** (Phase 5) | Integrate into consolidated core/UI; raw local display feed; tests |
| NDI reception | **Verified in GPUI Linux with NDI 6 runtime + sender** | Add config/settings parity, Windows, physical device validation |
| Recovery/diagnostics | **Partial**: GPUI has Phase 3–5 recovery/diagnostics; Electron has additional; Slint core lifecycle | Reconcile all recovery mechanisms/tests; structured logs |
| Legacy Electron data migration | **Missing** | Phase 2 importer |
| Works without Electron/Chromium | **Verified native GPUI** (headless Chrome optional external source) | Keep browser runtime excluded; final packaging audit |
| Windows and Linux builds verified | **Partial**: Slint branch Windows GNU cross-build; GPUI Linux release; GPUI Windows unverified | Build/test both; runtime validation where hardware permits |
| Automated tests pass | **Verified current branches** (115 GPUI, 155 Slint branch) | Unified workspace tests after consolidation; parity/regression gates |
| No critical feature silently omitted | **Not yet** — many gaps documented above | Track every row; resolve or record as intentional exclusion/limitation |

---

## Phase 1 progress update (2026-12-30)

Phase 1 is complete per `PHASE1_GPUI_FOUNDATION.md`:

- All reusable Phase 3.5 crates are now workspace members under
  `broadcast-native/crates/` with provenance; Slint UI was not ported and is
  absent from manifests and `Cargo.lock`.
- The default GPUI view is the restored five-region Live Psalms shell
  (48px header, 300px six-tab library, Preview/Programme/Broadcast centre +
  Grid/List/Reflow navigator, 292px Service panel, 56px production bar,
  1400×900 default / 1024×700 minimum), dark + light palettes, bundled Inter,
  settings overlay, search, menu and existing workspace overlay.
- The typed `app-core`/SQLite/TOML bridge is live in the GPUI app; Songs, Bible,
  Slides (native rendered thumbnails), Themes, Service and Preview/Programme
  workflows operate through `AppCommand::Content` and persist across restart;
  graceful Ctrl+Q shutdown closes the SQLite session.
- Workspace tests: **255 passed, 0 failed**; `--check` includes both broadcast
  engine and typed-core persistence smoke sequences; Xvfb GUI workflow verified
  (theme persistence, song Go-live -> rendered slides/service item/live
  Programme, restart persistence, graceful shutdown).

Remaining matrix rows (full presentation/scene editors, ticker/media/font/profile
workflows, Slide Settings sheet, Electron legacy import, unified Studio/Scene
Programme coordinator, GPUI secondary output windows, Windows WASAPI/Media
Foundation runtime, final installers) remain assigned to Phases 2–7 and are not
claimed complete by Phase 1.


---

## Phase 2 progress update (2026-12-30)

Phase 2 is complete per `PHASE2_PERSISTENCE_AND_LEGACY_IMPORT.md`:

- SQLite schema **v3** adds `app_metadata` plus resumable/idempotent
  `legacy_import_runs` and `legacy_import_items` journal tables with checksummed
  migration/backup.
- TOML config **v3** adds validated `[scene]`, `[broadcast]` (non-secret destinations
  only), `[network]` and `[outputs]` sections with v2→v3 backup/migration and secret
  exclusion.
- New `legacy-import` crate/CLI (`--import-legacy <path> [--dry-run] [--json]`)
  reads Electron localStorage LevelDB `.log/.ldb/.sst` and JSON exports, media/font
  vault exports/files, `.worshipflow` packages and `live-psalm-project` v1 files
  read-only; converts songs/themes/presentations/services to native content;
  preserves settings metadata; redacts/never copies stream keys; reports unsupported/
  corrupt entries; supports dry-run, resume and idempotent reruns.
- Shell feedback corrections: removed extra song/service footers, restored compact
  Service hint footer, original production bar (`Transition`, timer `00:00`/1m/5m/10m/
  Options, `Screen` Black/Clear/Logo/Freeze) and bundled Inter/DejaVu Mono typography.
- Verification: **266 tests passed**, CLI dry-run/real/repeat runs verified with source
  tree unchanged, config hints applied, secret scan clean, imported profile opens in
  GPUI showing imported content.

Full UI screen parity for Songs/Bible/Presentation editor/Slide Settings/ticker/media/
fonts/profile/sermon/pager/pads and unified Programme/output windows remains in
Phases 3–7.

---

## Phase 3 progress update (2026-12-31)

Phase 3 (worship management / Bible library) is complete per
`PHASE3_WORSHIP_MANAGEMENT.md`:

- **Bible tab parity:** new `app/src/ui/bible.rs` implements the original
  in-tab `Search scripture` + clear + `Import` layout, `{n} matches` search
  result rows with preview / `Take live` / `Append to current item`, compact
  Primary/Parallel rows with `Browse`/`Clear`, `Both versions` switch,
  `Translate to X`, whole-chapter/verses mode, three-level Old/New/All
  book/chapter/verse browser with back navigation/status notices and
  `Make presentation`.
- **Version picker & import:** `Select Bible version` / `Select parallel
  version` modal with search (Enter picks first selectable result), language
  filter/counts, persistent favourites/recent, source/status labels, license
  detail and `Use version`; `Import a translation` modal with Name/Abbreviation
  and JSON/XML import (legacy JSON shapes, Zefania/OpenSong/generic XML via
  `quick-xml`).
- **Licensing and defaults (updated 2027-01-01):** catalogue remains exactly
  the 14 Electron manifest entries, and all 14 are bundled/installed offline by
  default (12 English + 2 Swahili, NKJV active default), matching Electron.
  Licence metadata stays attached for export gating; custom JSON/XML imports
  carry explicit local-only metadata and never silently bundle restricted
  texts.
- **Domain/actions:** reference + keyword Bible search (35-hit cap), language
  grouping/localized book names, explicit browser add/verse/preview/take-live/
  append/Make-presentation workspace methods and typed actions; service add
  deduplicates by passage; whole-chapter default matches the original; whole
  chapter expansion works for partial custom translations.
- **Header search reconciliation:** removed the duplicate header inline search
  field; the header keeps the original global `Search` button/modal; Songs,
  Slides, Ticker and Media now have their own in-tab search bars.
- **Prior Phase 3 worship features retained:** song editor, theme editor,
  ticker announcements, global search, stage message, pager, pads, church
  profile, service manager/templates/notes, Slide Settings sheet, basic
  presentation editor, sermon outline generator, presentation transfer.
- **Verification:** see `PHASE3_WORSHIP_MANAGEMENT.md` for automated tests and
  Xvfb GUI workflow evidence; full-workspace tests and the pre-existing
  `phase5_tests` timing flake are recorded there.

---

## Phase 4 progress update (2026-12-31)

Phase 4 (editors, unified Programme and broadcast UI parity) is complete per
`PHASE4_EDITORS_AND_PROGRAMME.md`:

- **Presentation editor and renderer:** richer content model (shapes, effects,
  crop/border/radius/shadow, text styles, grouping), 10 layout presets, PNG/PDF/
  JSON export, legacy shape/effect conversion, 14 renderer tests and a real
  three-column GPUI editor verified with a valid three-page PDF export and
  restart persistence.
- **Unified Programme:** `ProgrammeSource::{Studio, Scene}` coordinator in
  `broadcast-core`; Studio slides and Scene documents share the authoritative
  compositor, transitions, black/clear, encoder/recording/network feed and
  Preview/Programme monitoring. `phase4_studio_tests` cover isolation and
  switching.
- **Broadcast UI/settings parity correction:** removed the custom header
  Studio/Scene toggle, custom `Native output windows` panel and custom
  Broadcast/Outputs More entries; restored the Electron Outputs dropdown,
  Broadcast & Streaming Setup modal (platform tabs, masked stream key,
  quality presets, log, real TCP test connection, Go live/Stop stream/Record),
  seven-section Settings dialog (Input & Output audio/monitor/encoder and
  display/transition sections), Scenes drawer, Preview `Slides/Scenes` toggle,
  Programme Clear slide, clickable footer stream telemetry, End-stream
  confirmation, and fixed-palette projected output windows (Audience, Stage,
  LED, Multiview).
- **Settings persistence/security:** non-secret audio, monitor, output and
  transition preferences persist in durable metadata and restore on restart;
  stream keys remain in memory only and are redacted from logs/diagnostics.
  GUI verified Source=Silent persistence across restart.
- **Verification:** targeted `broadcast-native` tests (11 passed including new
  streaming/output-feed tests), `--check`, workspace tests, and Xvfb GUI
  workflows with evidence in `docs/phase4-broadcast-evidence/`.
- **Remaining boundaries:** Windows runtime validation (WASAPI/Media
  Foundation), TLS/public-internet/NDI physical-device validation, SRT
  transport deferral and exact Electron scene-editor gesture parity are
  documented in `PHASE4_EDITORS_AND_PROGRAMME.md` §7.


---

## Phase 5 progress update (2026-12-31)

Phase 5 is complete for the documented Linux/native scope per
`PHASE5_NETWORK_NDI.md`: authenticated LAN HTTP/MJPEG/SSE display server,
scoped/expiring credentials, remote operator protocol v5, mDNS discovery,
optional NDI 6 receive, real X11/Chrome capture, native Network screen and
integration tests (`phase5_tests`, `phase5_capture_tests`, `phase5_ndi_tests`).
Remaining public-internet/TLS-proxy, physical NDI device, NDI send, Wayland and
Windows validation items are recorded as Phase 6/future deferrals.

## Phase 6 progress update (2026-12-31) — Milestone 6.1

Phase 6 has begun per `PHASE6_NETWORK_EXTERNAL_MEDIA.md`:

- Network configuration persists in durable metadata (`network.settings`) and
  restores on startup; max-client and per-IP rate-limit controls are exposed in
  the Network screen.
- NDI receive options (`NdiReceiveConfig`: bandwidth, pixel format, audio
  enable) persist in metadata (`media.ndi`), apply to
  `NDIlib_recv_create_v3`, recreate live NDI sessions on change and surface in
  the Network UI and Diagnostics.
- `MediaCapabilities` exposes explicit runtime states for X11 display/window
  capture, Browser source, NDI receive/send, Wayland capture and in-app TLS;
  the Network screen shows them with a refresh probe.
- Added `tests/phase6_network_media_tests.rs` and NDI config/capability unit
  tests. Persistent token vault/MFA/audit, WebRTC/TURN/in-app TLS, richer stage
  parity, NDI physical-device/send, Wayland capture and Windows backends remain
  open Phase 6 backlog and are not claimed complete.


---

## Phase 6 completion update (2026-12-31)

Phase 6 is complete for the host-verified Linux/native scope per
`PHASE6_NETWORK_EXTERNAL_MEDIA.md`:

- network/NDI settings persist and restore (`network.settings`, `media.ndi`);
- NDI receive options apply to live capture and recreate sessions on change;
- owner-only local credential vault (0600), credential rotation and redacted
  remote/credential audit are implemented and tested;
- external-media capability matrix reports X11/Chrome/NDI/Wayland/TLS states;
- Stage parity derives current/next reference, subtitle, translation, section,
  text and notes from live Studio surfaces or scenes;
- native output windows support double-click fullscreen, persisted display
  selection with hot-unplug clamping, and Multiview cue/notes/countdown;
- verification: 5 Phase 6 integration tests + vault/NDI config unit tests +
  Phase 5 regression (3) + app tests (14) passed; Xvfb evidence in
  `docs/phase6-network-evidence/`.

Documented Phase 7/deployment boundaries remain: WebRTC/TURN/in-app TLS,
MFA/keyring encryption/external SIEM, physical NDI devices/NDI send,
Wayland/PipeWire/Browser audio, Windows/macOS media backends and hardware soak.


---

## Phase 7 completion update (2026-12-31) — production-readiness sign-off

Phase 7 is complete for the host-verifiable scope per
`PHASE7_PRODUCTION_READINESS.md`:

- production Diagnostics now shows the native device catalogue instead of the
  legacy mock catalogue/simulated transport telemetry; header status reflects
  the real BroadcastEngine;
- no Slint/Electron/Tauri/WebView/CEF dependency remains in manifests/lockfile
  (automated gate);
- offline-safe update manifest check added (`app/src/update.rs`,
  Settings/More UI and `--check-update` CLI);
- compositor soak/performance sample, packaging/update gates and app update
  tests added; installer script payload includes Phase 6/7 docs and example
  update manifest;
- explicit parity sign-off records unverified hardware/external boundaries
  (Windows/macOS backends, physical NDI/NDI send, Wayland/PipeWire, WebRTC/
  TURN/in-app TLS, MFA/keyring) rather than claiming them complete.
