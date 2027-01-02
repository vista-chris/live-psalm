# Live Psalms 2.0 — Phase 0 Repository Audit and Migration Plan

**Audit date:** 2026-12-30  
**Working directory:** `/home/chris/Desktop/broadcast` (legacy `main` checkout, plus untracked `broadcast-native/`)  
**Status:** Phase 0 complete (audit + migration architecture + feature-parity matrix). No application code was changed in this phase.

---

## 1. Executive summary

Three distinct code bases exist and must not be conflated:

1. **Latest Electron/React application** — local `main` branch at `e06eada`,
   version `1.5.39` (`VERSION`), with reference docs in `docs/` and source in
   `src/`, `electron/`, `native/`, `scripts/`, `tests/`.
2. **Frozen reference snapshot** — commit `ed036af` (2026-12-13), pinned as the
   `live-psalm` git submodule (`160000 commit ed036af...`) in the existing Rust
   branch. This is **not** the latest Electron behaviour: local `main` is
   **101 commits ahead** of it.
3. **Existing Rust foundation** — branch `origin/phase-3.5-production-parity`
   (`02d7e65`, single commit): a 13-crate Rust workspace implementing
   presentation/song/Bible/service/Slide Settings/runtime content, SQLite
   storage, TOML config, native rendering, platform adapters and a **Slint**
   UI. It bundles the frozen `live-psalm` snapshot as a submodule and reports
   155 passing tests.
4. **Working native implementation** — untracked `broadcast-native/` directory
   in this checkout: a separate **GPUI** workspace (`broadcast-core` + `app`)
   built through Phases 1–5 (scene engine, CPU compositor, ALSA/V4L2/FFmpeg
   media, H.264/AAC encoding, RTMP/RTMPS, recording, authenticated network
   displays, NDI 6 receive, X11 display/window capture, Chrome Browser source,
   packaging). It has 115 passing tests but **does not contain** the Phase 3.5
   content domain (presentations/songs/Bible/services/Slide Settings), SQLite,
   TOML, legacy Electron import, or the original five-region Live Psalms shell.

**Core conclusion:** the migration target is a consolidation of the useful
Phase 3.5 Rust crates and the `broadcast-native` media/broadcast foundation into
one GPUI application. Neither implementation can be discarded, and neither is a
complete replacement today. A direct Git merge of unrelated histories is not
safe or appropriate; the content/storage/config/commands crates should be ported
with provenance into the `broadcast-native` workspace, the Slint UI removed
only after GPUI parity, and `broadcast-native`'s scene/broadcast/network engines
integrated with one authoritative Programme coordinator.

---

## 2. Repository and source-of-truth audit

### 2.1 Git state and branches inspected

| Item | Finding |
| --- | --- |
| Local checkout | `main` at `e06eada` (`feat: align encoders with OBS defaults and simplify studio UI`), `VERSION` = `1.5.39` |
| Remotes | `origin` = `https://github.com/vista-chris/live-psalm.git` |
| Rust branch | `origin/phase-3.5-production-parity` at `02d7e65` (`Add native Phase 3.5 production-parity implementation`) |
| Working tree | `?? broadcast-native/` only; no tracked files modified |
| Alternate Rust tree | Extracted for read-only audit from `git archive origin/phase-3.5-production-parity` |
| Frozen snapshot | `live-psalm` submodule at `ed036af1e76876f5027c0696a0db58d27027f18` (2026-12-13, `fix: restore backgrounds after restart and preserve numbered Bible books`); `VERSION` did not yet exist at that commit |
| Divergence | `ed036af..main` = **101 commits**, **112 files changed**, **18,941 insertions / 5,860 deletions** (`src`, `electron`, `native`, docs/packages) |

### 2.2 Latest Electron `main` vs frozen `ed036af` snapshot

The latest `main` is materially newer than the snapshot bundled in the Rust
branch. Post-snapshot changes observed in `git log ed036af..main` include:

- **Native renderer/engine/performance:** D3D11 program texture renderer and
  projector core, line control protocol, custom-font loading, text shape/gradient/
  vertical layout, image WIC decode, Media Foundation camera/video decode,
  desktop/window capture layers, NDI raw RGBA stream into shared texture,
  Chromium browser-source frames into native texture layers, presentation
  snapshots as raw slide textures, WebCodecs fed from native program texture
  readback, scene crossfade/slide/zoom transitions, crop/rounded clip/flip/
  shadow/gradient fixes, animated render loop, scene activation graph, adaptive
  bitrate.
- **Audio:** OBS-style microphone/programme audio mixer, expanded audio input
  graph and monitor output, drift-aware media clock and audio retiming, scene
  audio monitor.
- **Programme feed & displays:** capped raw RGBA program mirror frames, raw
  program mirror in Audience/LED, standalone all-live multiview window, output
  display mode/mirroring, display hotplug/recovery work, stage/scene screenshot
  fixes, audience flash/transition scoping.
- **Broadcast/streaming/NDI:** WebCodecs streamer recovery and media transport
  sender, stream recovery/status, encoder detection and OBS-default alignment,
  NDI receiver settings/raw RGBA mode/lifecycle hardening/retry, NDI audio,
  broadcast diagnostics, OBS integration **removed** in `3bd5e9f`.
- **Content/UI:** Slide Settings line-height and top/bottom band placement,
  Bible presentation/translation library recovery, theme background hydration
  and scoped settings, scene-editor crop/source settings changes (some
  reverted), studio UI simplification.

**Audit discrepancy to retain:** the prompt states the latest Electron
implementation has 30 bundled Bible translations. The inspected `main` tree
contains `src/data/bibles/manifest.json` with **14 bundled translation entries**
(12 English + 2 Swahili; 14 JSON files + manifest). `phase-3.5` bundles only
**ASV and BSB** (2 public-domain translations). Before packaging translations,
the actual manifest/licensing/provenance must be audited; do not silently reduce
availability to 2, and do not redistribute restricted translations. Any custom
or API translations outside those 14 files must be separately inventoried.

### 2.3 Existing Rust branch `phase-3.5-production-parity` (`02d7e65`)

**Workspace (13 crates + app):**

| Crate | Size / role | Reuse assessment |
| --- | --- | --- |
| `apps/live-psalm` | CLI/composition root: bootstrap, Slint window, callbacks → typed commands, event pump, shutdown, smoke test | Rewrite entry point for GPUI; preserve CLI/smoke/shutdown semantics |
| `app-core` | Runtime/bootstrap, command actor, lifecycle, shutdown, subsystem registry, typed CoreHost/CoreHandle | **Reuse** as application core foundation; integrate broadcast/media/network subsystems |
| `app-commands` | Typed `AppCommand`, `ContentAction`, `PresentationEdit`, typed outcomes/errors/handlers | **Reuse and extend** with media/broadcast/network/output commands |
| `app-events` | Typed events, correlation IDs, bounded event bus | **Reuse**; add media/broadcast/network/output events |
| `app-state` | Authoritative workspace snapshot/lifecycle state | **Reuse**; extend with unified broadcast/network/scene state projections |
| `app-config` | Versioned TOML preferences, migration, atomic writes, corrupt-file quarantine, backups, future-version refusal, 1400×900/min 1024×700 defaults | **Reuse** as config authority; add broadcast/network/scene prefs |
| `app-logging` | Structured tracing, JSONL + compact stderr, flush guard | **Reuse**; ensure secret/token redaction |
| `storage` | SQLite schema v1 sessions + v2 `content_documents` JSON records, checksummed migrations, pre-migration backups, session journal | **Reuse**; add schema migrations for scene/broadcast/network/legacy import |
| `content` | Presentation documents/editor, Slide Settings/themes, songs, Bible, services/templates, Preview/Program runtime, OutputManager, project import/export, portable `live-psalm-project` v1 | **Reuse** as content/domain authority; integrate with broadcast Programme scene output |
| `render` | Native tiny-skia/ab_glyph/fontdb slide/stage/transition/output renderer, bundled Inter font/OFL | **Reuse** for presentation/stage/Presentation output; reconcile with scene compositor into one Programme output |
| `platform` | Windows/Linux OS identity, native dirs, display enumeration (X11 RandR/Windows), window contract, device/shutdown/notification contracts | **Reuse** and extend media/network capability state |
| `ui-models` | Read-only UI projection + event reducer | **Reuse**/adapt as GPUI view-model input |
| `ui` | Slint `.slint` views/components (83 files, 13,917 lines), Slint adapters, icons, flags; includes OBS view/icon leftovers | **Replace** with GPUI; remove Slint dependency/build after parity; remove OBS UI per scope |

**Measured size/tests:** 35,270 Rust lines, 13,917 Slint lines, 155 tests, 3
integration test files (`core_lifecycle`, `phase3_workflows`,
`phase35_workflows`); `cargo test --workspace` reported 155 passed on its host;
Windows GNU workspace check/executable build reported passed; Linux Xvfb smoke
passed. Native dependencies `rusqlite`/bundled SQLite, `toml`, `uuid`, `sha2`,
`chrono`, `async-trait`, `os_info`, `tempfile` and Slint are present in the
local Cargo registry cache, so offline consolidation is feasible; Slint will be
removed from the final build graph.

**Implemented content flows (per code/docs, not just UI controls):**
- Persistent presentation documents with slides, text/image/video element
  models, backgrounds, transitions, themes, editor operations (select/multi-
  select/copy/paste/undo/redo/nudge/reorder/duplicate), notes, autosave.
- Slide Settings separated from Presentation Slides with Global/Bible/Songs
  scopes, overrides, reset and line-height correction.
- Song library/editor, original heuristic lyrics parser/section shortcuts,
  section/arrangement model, song conversion to service slides, CRUD,
  add-to-service/go-live, collection import/export.
- Offline Bible library with ASV + BSB, passage selection/range/whole chapter,
  parallel translation, keyword search, licence-aware import/export and one-
  verse-per-slide generation.
- Service/template library, item CRUD/ordering/duplication/move/remove,
  linked sources, notes, launch into Preview/Program, templates (6), portable
  `live-psalm-project` v1 import/export and library file transfers.
- Preview/Program independent state, send/take, next/previous/goto, black/
  clear/restore, transitions, output assignment plans (Audience/Stage), native
  output window scaffolding/recovery and X11/Windows display enumeration.
- TOML preferences, SQLite schema v2 + backups/session journal, structured logs,
  clean shutdown/smoke test.

**Known gaps/limitations recorded by the branch itself:**
- Media decode/import, audio/video device engines, streaming/recording, NDI,
  ticker output, OBS/WebSocket, scene-source creation, multiview and full scene
  engine are explicitly out of Phase 3.5 scope (UI controls disabled/truthful).
- Presentation authoring depth gaps: shape objects, layout presets, canvas
  zoom/grid/snap, full image crop/border/shadow/radius inspector; some original
  JSON objects would be lost on import.
- Song editor lacks live draft preview; file I/O uses path dialog not native
  picker; output UI lacks per-display resolution/aspect chooser and LED role
  (core plans Audience/Stage only).
- No legacy Electron localStorage/IndexedDB/media-vault/font-vault import.
- OBS Slint files/icons still exist (`views/obs.slint`, `icons/obs.svg`) from
  older UI; must be removed/excluded from the final product (main removed OBS).
- No cross-platform runtime verification beyond Windows GNU cross-build; no
  two-physical-display manual validation.

### 2.4 Working native foundation `broadcast-native/` (Phases 1–5)

**Workspace:** `broadcast-core` library (`src/`) + `broadcast-native` GPUI app
(`app/src/`), 50,448 Rust lines, 115 passing tests, release `.deb`/`.run`/tar.gz
packaging in `dist/`.

**Implemented and verified:**
- Phase 1/2: scene library/model/activation graph/transitions, CPU software
  compositor (tiny-skia/cosmic-text), Preview/Programme surfaces, bounded
  Programme queue, background render worker, GPUI shell and scene editor.
- Phase 3: ALSA capture/monitoring via dlopen, real Programme mixer/limiter/
  meters/delay, V4L2 camera capture, FFmpeg local media playback, shared source
  lifecycle, media clock/sync diagnostics.
- Phase 4: supervised FFmpeg H.264/AAC encoding, shared profile FLV fan-out,
  per-destination bounded queues, RTMP/RTMPS muxers, retry/reconnect isolation,
  ABR profile restart, MP4/MKV/FLV recording with ffprobe validation, secret
  redaction.
- Phase 5: authenticated Tokio network server, audience/stage/LED MJPEG/SSE
  outputs, scoped expiring tokens/revocation/rate limits, mDNS discovery,
  versioned remote operator API, X11 display/window capture, headless Chrome
  Browser sources, NDI 6 discovery/video/audio receive (optional runtime),
  Network screen + diagnostics, installer packaging.
- Modern shadcn-inspired GPUI form controls (inline text inputs with cursor/
  selection/clipboard, selects, switches, sliders) and subtle hairline cards.

**Missing relative to the full Live Psalms migration:**
- No SQLite persistence, TOML configuration, content domain for songs, Bible,
  presentations, services/templates, themes, Slide Settings, project/legacy
  import/export, ticker, media library/font vault, church profile, sermon mode,
  pager/pads/auto-advance, emergency black/clear/logo/freeze, or search.
- UI is not the original five-region Live Psalms shell (1440×900 4-tab/5-tab
  broadcast workspace; original requires 1400×900/min 1024×700, header, six-tab
  library, centre studio, 292px Service panel, production bar).
- No Windows runtime validation for media/broadcast/network/capture; several
  subsystems are Linux-specific/explicitly unsupported elsewhere.
- `--check` exercises legacy smoke path; real Phase 4/5 paths covered by
  integration tests/GUI QA.
- OBS already absent (correct); SRT deferred; internet needs external TLS proxy.

### 2.5 Dependencies and offline build constraint

- Local cargo registry cache contains both GPUI 0.3/tokio/image/etc. and the
  Phase 3.5 stack (rusqlite 0.44/libsqlite3-sys, toml 1.2, uuid, sha2, chrono,
  async-trait, os_info, tempfile, tracing, Slint 1.19.1). GPUI workspace builds
  offline with `.cargo/config.toml` fontconfig dlopen setting.
- Consolidation must keep `cargo test --offline --workspace` working and avoid
  adding unavailable dependencies. `rusqlite` with bundled SQLite avoids system
  `libsqlite3-dev`; SQLite C compilation is permitted by the selected stack.
- Final build must exclude Slint crates/build scripts after GPUI replacement;
  Chromium/Electron/WebView/Tauri remain excluded (headless Chrome is an
  optional external Browser-source capture tool, not an app frontend/runtime).

---

## 3. Target migration architecture

```
┌──────────────────────────────────────────────────────────────────────────┐
│ GPUI FRONTEND (broadcast-native/app)                                    │
│  Header · 6-tab library · Preview/Programme/Broadcast centre ·          │
│  Service panel · production bar · editors/dialogs/overlays/settings     │
└───────────────────────────────┬──────────────────────────────────────────┘
                                │ UI command adapter + snapshot/event view model
┌───────────────────────────────▼──────────────────────────────────────────┐
│ APP CORE (ported app-core/app-commands/app-events/app-state/app-config) │
│  single actor · typed commands/events · authoritative AppState          │
│  orchestration of content, scene/media, broadcast, network, outputs     │
└───────┬─────────────────┬──────────────────┬──────────────────┬──────────┘
        │                 │                  │                  │
┌───────▼──────┐ ┌────────▼─────────┐ ┌──────▼─────────┐ ┌──────▼─────────┐
│ CONTENT      │ │ SCENE / MEDIA    │ │ BROADCAST      │ │ OUTPUT MANAGER │
│ (ported      │ │ broadcast-core   │ │ broadcast-core │ │ unified:       │
│ content)     │ │ scene engine,    │ │ FFmpeg encode/ │ │ Audience/Stage/ │
│ present/song/│ │ CPU compositor,  │ │ RTMP/RTMPS/rec, │ │ LED/Multiview/  │
│ Bible/service│ │ audio engine,    │ │ network server, │ │ Programme feed, │
│ SlideSettings│ │ media/capture    │ │ remote operator │ │ native windows, │
│              │ │                  │ │                │ │ network + NDI   │
└───────┬──────┘ └────────┬─────────┘ └──────┬─────────┘ └──────┬─────────┘
        │                 │                  │                  │
┌───────▼─────────────────▼──────────────────▼──────────────────▼─────────┐
│ PERSISTENCE & PLATFORM (storage SQLite, app-config TOML, platform)     │
│  schema migrations · backups · legacy Electron read-only importer ·    │
│  Windows/Linux dirs/displays/window/device/notification/shutdown       │
└─────────────────────────────────────────────────────────────────────────┘
```

### 3.1 Key reconciliation decisions

1. **Workspace location:** port Phase 3.5 crates into
   `broadcast-native/crates/` with provenance notes/tests and add them as
   workspace members alongside existing `broadcast-core`/`app`. Do not copy the
   Slint UI crate. Keep `broadcast-native` as the new GPUI application entry
   point. Keep `live-psalm/` legacy reference untouched in the parent repo.
2. **Safe history strategy:** no direct Git merge between `main` legacy and
   `phase-3.5-production-parity`. Use a manifest/provenance record for ported
   crates; keep original branch intact; reconcile latest `main` changes by
   feature audit (not by copying `live-psalm/` over newer code).
3. **One authoritative Programme output:** define a single
   `ProgrammeCoordinator` in the app core. It owns the active output source:
   either the presentation/service runtime's rendered slide frame (from ported
   `content` + `render`) or the scene compositor frame (from `broadcast-core`).
   Exactly one authoritative Programme frame/audio stream is published per tick
   to outputs, Phase 4 encoder/recording, Phase 5 network hub and multiview.
   Presentation runtime and scene compositor must not each independently feed
   outputs. Detailed source-mode switching/transition rules are a Phase 4
   deliverable and must be documented/tested before wiring outputs.
4. **One audio engine:** `broadcast-core` Phase 3 audio engine remains the
   authoritative Programme audio path (microphone/line/Programme scene/media/
   NDI). Ported content renderer generates media/slide visuals; any song/Bible/
   media audio intended for broadcast is routed through the existing media
   mixer rather than a second mixer. Legacy Electron's OBS-style audio features
   (per-channel mic/programme, monitor, drift/retiming, scene audio monitor)
   are parity targets to map into this engine.
5. **One output manager:** unify branch `content::runtime::OutputManager`
   (Audience/Stage display plans/recovery) with broadcast-native Phase 5
   output roles (Audience/Stage/LED/Multiview/Programme feed + native windows +
   network + NDI). Preserve role-specific layouts (stage current/next/notes/
   countdown/cue; LED dimensions/aspect; multiview all-live). Native local
   output windows should consume shared raw RGBA frames/buffers, not JPEG
   round trips; network displays use shared MJPEG/SSE as validated.
6. **One config/storage authority:** ported `app-config` TOML + `storage` SQLite
   become authoritative for app/content; migrate broadcast/network/scene/output
   settings into TOML/SQLite with versioned migrations and backward-compatible
   project format `live-psalm-project` v1. Preserve stable ids, media/font
   references, themes/preferences and custom Bible licensing metadata.
7. **Legacy Electron data import:** read-only importer for detected Electron
   localStorage/IndexedDB/media-vault/font-vault locations, staged into native
   storage with versioned migration journal, idempotency/duplicate checks,
   resume support, unsupported/corrupted record report, and **never deleting or
   modifying Electron data**. Must not require Electron runtime.
8. **Slint removal gate:** GPUI must reach workflow parity before removing
   Slint crates/deps/build integration; during transition keep Slint crate
   isolated and not linked into the final app binary. Remove OBS Slint views/
   icons immediately when porting UI scope.
9. **Platform capability states:** every media/capture/network/NDI feature
   reports supported/unsupported per OS. Ported `platform` supplies Windows/
   Linux dirs/displays/window contracts; broadcast-native capture (X11/XWayland
   vs Windows), audio (ALSA vs Windows backend), browser capture (Chrome path),
   NDI (runtime path per OS) require explicit implementations/declared
   unsupported states.
10. **Browser/WebView rule:** final app frontend is GPUI only; no Electron,
    Chromium, React, TypeScript, WebView or Tauri in the application. Optional
    external headless Chrome is only a Browser scene-source capture backend
    (reported unavailable if absent). Browser scene sources may use native
    texture/frame ingestion.

### 3.2 Dependency and migration risk register

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Two renderers/scene models (content `Presentation` vs broadcast-core `SceneElement`) | Competing Programme output / regressions | Single ProgrammeCoordinator + explicit source modes; parity tests compare legacy slide vs scene output |
| Two output managers/roles | Conflicting display assignments/recovery | Unify around one OutputManager; port role/display/recovery tests |
| Slint UI port size (~14k lines across 83 files) | Long UI migration / feature loss | Port screen-by-screen with UI fidelity matrix; preserve ui-models; GPUI primitives; compare screenshots/workflows |
| 101 post-snapshot Electron commits | Missing newest behaviour (native renderer, audio, multiview, raw feed, WebRTC mirror, encoder defaults, OBS removal) | Feature-by-feature reconciliation against `main`; prioritize functional parity; record intentional exclusions |
| Legacy storage formats (localStorage/IndexedDB/media/font vaults) | Data loss on migration | Read-only importer with dry-run reports, idempotent staged writes, backups, no deletion |
| Bible translation count/licensing | Wrong scope or licence violation | Audit actual manifest (14 current bundled), separate redistributable vs local-only; preserve custom translations/licensing metadata |
| Windows runtime gaps | Claimed cross-platform features fail | Explicit capability matrix; platform traits; Windows build + targeted tests; only claim verified runtime |
| Offline dependency cache versions | Build failures during consolidation | Use cached versions, keep Cargo.lock controlled, no new unvendored crates |
| OBS files/UI in branch vs removed in main | Scope violation | Delete/exclude OBS views/icons/settings/tests; audit grep gate |
| NDI/browser/network external dependencies | False claims when absent | Explicit runtime probes/diagnostics; optional tool integration; automated skip/report limits |

---

## 4. Phase 0 deliverables and next phase plan

**Phase 0 status:** COMPLETE — repository audit, architecture boundaries,
migration strategy, feature-parity matrix (`PHASE0_FEATURE_PARITY_MATRIX.md`).

**Recommended implementation order (one phase at a time):**

- **Phase 1 — GPUI foundation & interface migration:** establish consolidated
  `broadcast-native` workspace with ported `app-core/app-commands/app-events/
  app-state/app-config/app-logging/storage/content/ui-models`; build GPUI
  five-region shell (1400×900, min 1024×700), header, six-tab library, centre
  workspace, Service panel, production bar, shadcn-style primitives, dialogs/
  menus/search/settings; connect typed commands/events; add screenshot/workflow
  parity tests; no Slint build dependency in final binary.
- **Phase 2 — application core/data integration:** SQLite schema v2 + new
  migrations, TOML config, legacy Electron read-only importer, project/package
  import-export, persistence/restart/import idempotency tests.
- **Phase 3 — worship management:** complete Songs/Bible/Slide Settings/themes/
  presentations library/service management/ticker/media/fonts/profile/search/
  settings/countdown/sermon/pager/pads/emergency workflows in GPUI; port
  branch's 155 tests and close documented UI gaps.
- **Phase 4 — editors & rendering:** complete presentation editor (shapes,
  layouts, crop/border/shadow/radius, transforms, export PNG/PDF/JSON, multi-
  select/grouping where supported), scene editor parity, unified Programme
  coordinator for presentation vs scene modes, Preview/Programme, transitions,
  multiview, native output windows, source activation and raw buffer fan-out.
- **Phase 5 — broadcast engine integration:** integrate Phase 4 native engine
  (FFmpeg discovery/encoder probes/software+hardware paths, H.264/AAC, RTMP/
  RTMPS providers, recording, session manager, recovery, adaptive bitrate,
  diagnostics) and reconcile newest Electron broadcast/audio/video/WebCodecs
  semantics; remove legacy mock/placeholder controls or label unavailable.
- **Phase 6 — network & external media:** unified Audience/Stage/LED/Multiview
  outputs, authenticated server, token/link management, remote control, shared
  Programme feed, raw local frame delivery vs MJPEG/SSE network, NDI receive
  parity/settings, discovery, client recovery, cross-platform capability states.
- **Phase 7 — production readiness:** Windows/Linux runtime verification, long
  soak/media tests, performance profiling, legacy migration verification,
  installer/portable packaging, update mechanism, remove remaining Electron/
  Slint/placeholder dependencies, full regression and documented parity sign-off.

**Unresolved decisions requiring explicit confirmation before Phase 4/5
implementation:**
1. Presentation/service runtime vs scene engine Programme source precedence and
   switching semantics (how Studio slide output and Scene broadcast output share
   one Programme pipeline/transition/output consumer).
2. Bible translations packaging/licensing: actual 14-entry main manifest vs
   requested 30; which translations are redistributable vs local-only/custom.
3. Exact Windows audio/video capture backends (WASAPI/Media Foundation etc.)
   and level of runtime verification available on this host.
4. Whether local output windows must be native GPUI secondary windows in Phase
   4 (recommended) or can initially reuse OS-toolkit windows through the
   platform abstraction.

---

## 5. Post-audit decision confirmation (2026-12-30)

The four blocking decisions were confirmed by the product owner before Phase 1
coding:

1. **Programme pipeline:** one authoritative pipeline; Studio and Scene are
   explicit source types and **Take** determines the active source. The unified
   coordinator remains a Phase 4 deliverable; Phase 1 preserves the existing
   Scene/Broadcast workspace behind an explicit workspace overlay and labels it
   as the Scene engine.
2. **Bible packaging:** manifest-driven; package the 14 verified entries in the
   inspected latest Electron manifest subject to per-translation licensing.
   Local-only and custom translations remain supported. (The ported Phase 1
   foundation still contains the original ASV/BSB pair; expansion is scheduled
   with the Bible/library phase.)
3. **Windows media:** first-class target — WASAPI and Media Foundation with
   native runtime validation required. Linux ALSA/V4L2/X11 remain first-class
   and verified on this host.
4. **Output windows:** GPUI secondary windows with a separate
   compositor/output rendering path.

Phase 1 implementation and verification are recorded in
`PHASE1_GPUI_FOUNDATION.md`.
