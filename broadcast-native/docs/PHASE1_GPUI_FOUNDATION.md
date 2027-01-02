# Live Psalms 2.0 — Phase 1 GPUI Foundation and Interface Migration

**Date:** 2026-12-30  
**Status:** COMPLETE (foundation, restored five-region shell, typed core bridge, real workflow verification)  
**Scope rule:** Phase 1 establishes the consolidated workspace and runnable GPUI shell. Later phases complete the full screen-by-screen parity listed in `PHASE0_FEATURE_PARITY_MATRIX.md`.

---

## 1. Confirmed migration decisions

The following decisions were confirmed before implementation and now govern Phases 1–7:

1. **One authoritative Programme pipeline.** Studio and Scene are explicit source
   types; **Take** determines the active source. Exactly one Programme frame/audio
   stream will feed outputs, encoding/recording, network distribution and
   multiview. Until Phase 4 completes that coordinator, the existing native
   scene/broadcast engine remains available through the Workspaces menu and is
   labelled as the Scene engine in the shell.
2. **Manifest-driven Bible packaging.** Package verified translations from the
   manifest subject to licensing (14 verified entries in the inspected latest
   Electron `main` manifest), while retaining support for local-only and custom
   translations. Phase 1 keeps the ported 2-translation ASV/BSB foundation; the
   manifest/licensing packaging work belongs to Phase 2/3.
3. **Windows media is a first-class target.** WASAPI and Media Foundation with
   native runtime validation are required; Linux backends remain first-class.
4. **Output windows are GPUI secondary windows.** Native windows with a separate
   compositor/output rendering path, sharing the Programme feed without JPEG
   round trips for local displays.

---

## 2. Workspace consolidation

`broadcast-native/` is now the single Rust workspace containing both the existing
GPUI broadcast foundation and the useful crates from
`origin/phase-3.5-production-parity` (`02d7e65`):

```
broadcast-native/
├── Cargo.toml                 # workspace: broadcast-core + app + 11 ported crates
├── app/                       # GPUI desktop application (five-region shell + workspaces)
├── src/                       # broadcast-core: scene/media/audio/broadcast/network engines
├── crates/
│   ├── app-commands/          # typed AppCommand / ContentAction / outcomes / errors
│   ├── app-config/            # versioned TOML config, migrations, backups
│   ├── app-core/              # actor runtime, bootstrap, lifecycle, graceful shutdown
│   ├── app-events/            # typed events, correlation ids, bounded event bus
│   ├── app-logging/           # structured JSONL logging
│   ├── app-state/             # authoritative state/snapshot/workspace projection
│   ├── content/               # presentations, songs, Bible, services, Slide Settings, runtime, projects
│   ├── platform/              # Linux/Windows dirs, display enumeration, lifecycle contracts
│   ├── render/                # native tiny-skia/ab_glyph presentation renderer + bundled Inter
│   ├── storage/               # SQLite migrations v1/v2, checksums, backups, sessions, content docs
│   └── ui-models/             # read-only event/snapshot reducer
└── docs/                      # Phase 0 audit/matrix + Phase 1 report + engine docs
```

Provenance is recorded in `crates/PROVENANCE.md`. The Slint `ui` crate was not
ported; there are **no Slint dependencies** in any workspace manifest or
`Cargo.lock`. OBS views/icons/settings were not ported (OBS remains excluded).

A shared Linux link shim (`crates/platform/build.rs`, alongside `app/build.rs`)
creates unversioned `libxcb`/`libxkbcommon`/`libxkbcommon-x11` symlinks in
`OUT_DIR` when a machine only has runtime libraries, so the ported crates' tests
link offline without requiring `-dev` packages.

---

## 3. Restored Live Psalms GPUI shell

The default GPUI view is the original five-region studio layout (replacing the
old internal Phase 5 header/tab screen):

| Region | Geometry | Phase 1 implementation |
| --- | --- | --- |
| **Header** | 48px | Live Psalms logo/name, Saved status, service + display subtitle, centered search field (Ctrl-consumer-ready, real inline editing and cursor/clipboard behavior), theme toggle, Outputs, More menu |
| **Library (left)** | 300px | Six tabs: Songs, Bible, Slides, Ticker, Media, Themes; real content lists and actions; search binds to active library query |
| **Workspace (centre)** | flexible | Preview / Programme / Broadcast monitor row, preview & programme transport, operator toolbar, slide navigator with Grid / List / Reflow modes |
| **Service (right)** | 292px | Selected service, item count, Add menu (selected song/passage/presentation/heading), flat item rows, selected-item Preview/Take live/Up/Down/Duplicate/Remove |
| **Production bar (bottom)** | 56px | Stream start/stop + status, Programme transition override, countdown timer (1m/5m/start/pause/reset), Black/Clear/Restore |
| **Window** | 1400×900 default; 1024×700 minimum | Set in `WindowOptions`; title “Live Psalms”; bundled Inter registered with GPUI |

Visual contract follows `docs/design-system.md`:

- Neutral graphite surfaces and warm neutral light palette; dynamic palette
  tokens (`app/src/ui/theme.rs`) update every screen without restart.
- 1px hairline borders, flat rows with dividers, neutral buttons with one
  light-ink primary action, state-only live/preview/success/warning colours.
- Bundled Inter variable font from `crates/render/assets/Inter-Variable.ttf`
  registered with GPUI after window creation (avoids the GPUI Linux font DB
  ordering issue observed during verification).
- Shadcn-style GPUI primitives preserved: inline text inputs with cursor,
  selection, Home/End, Ctrl+A/C/X/V, Enter/Escape; custom selects; switches;
  click/drag sliders; segmented controls; dialog/settings overlay.

### Implemented shell workflows in Phase 1

- **Songs:** real filtered list, select, Add to service, Go live (creates
  slides + service item + Preview/Programme).
- **Bible:** translation/book/chapter selectors, whole-chapter and parallel
  switches, keyword search results, verse selection, Add to service, Go live.
- **Slides:** filtered presentation library, create, open into Preview, add to
  service; native rendered thumbnails via the ported `render` crate.
- **Themes:** active-theme selection, duplicate, current theme indicator.
- **Media:** derived media references from presentation content with filter;
  full media/font vault workflows remain Phase 3.
- **Ticker:** truthful Phase 1 target panel; routing connects with unified
  Programme outputs in later phases (no fake live control).
- **Monitors:** Preview and Programme render through the native presentation
  renderer with black/clear/blank states, transition label and slide transport.
  Broadcast monitor shows the existing scene engine Programme with scene name
  and “Open studio” to the preserved workspace.
- **Service:** add/select/preview/take-live/duplicate/move/remove items,
  selection state, service notes/title subtitle.
- **Settings overlay:** appearance switch (Dark/Light), application/core
  revision, config/storage paths, content counts, subsystem statuses, startup
  warnings, dismiss/Close/Escape.
- **Search:** header field edits the active library query through typed content
  commands (Songs/Bible/Slides) or local filter (Media).
- **Workspace overlay:** existing scene/broadcast, scene editor, outputs,
  network and diagnostics screens remain reachable from More / toolbar /
  Outputs, with a Studio return button and Escape return. This is transitional
  until Phase 4/5 consolidate the Programme pipeline.

---

## 4. Typed command/event bridge

`app/src/services.rs` owns the `CoreHost` bridge:

- `CoreServices::bootstrap()` starts the Tokio runtime, logging, TOML config,
  SQLite storage and seeded/loaded `ContentWorkspace` via the ported `app-core`.
- Commands are submitted with `CoreHandle::submit` on the bounded (64) actor
  queue; no UI-thread persistence or blocking disk I/O.
- `UiState` folds typed event envelopes into immutable snapshots; `poll_events`
  drains events on the UI tick, requests a resnapshot on lag, maps failures to
  the banner and synchronizes the colour palette with persisted theme.
- `cx.on_app_quit` calls `shutdown_core()`; `CoreHost::shutdown` closes the
  SQLite session and flushes logs. `Ctrl+Q` removes the window, which triggers
  app quit and graceful core shutdown.
- Startup failure renders a real error screen with a Retry action.

All durable shell mutations go through `AppCommand::Content(ContentAction)`
and are persisted to SQLite (`content_documents`) and TOML (`config.toml`).

---

## 5. Verification evidence

### Automated tests

- `cargo test --offline --workspace`: **255 passed, 0 failed, 0 ignored**
  across **35 test/doc-test result groups**.
  - Ported crates: content 43 unit + 10 integration workflows, storage 10,
    render 10, platform 9, app-core/app-commands/app-state/app-events/
    app-config/app-logging/ui-models suites all pass.
  - Existing broadcast/network/media suites remain passing (Phases 1–5).
  - GPUI app tests (3): render worker mirroring; shell core bridge
    bootstrap/command/event/theme persistence; song Go-live workflow updating
    service/Preview/Programme and surviving restart.
- `cargo build --offline -p broadcast-native`: succeeds.
- `./target/debug/broadcast-native --check`: passes both the existing broadcast
  engine smoke sequence and the new typed-core/SQLite persistence smoke sequence
  (seeded content, create presentation, add slide, graceful shutdown, reopen and
  verify persistence).

### Real GUI workflow checks under Xvfb (1440×900 X server, 1400×900 app window)

1. Launched fresh isolated profile; shell rendered restored five-region layout
   with seeded real songs/presentation/service and native-rendered slide
   thumbnails. No electron/Chromium/Slint runtime involved.
2. Dark and light theme toggles clicked in the header; palette switched live,
   `config.toml` updated to `theme = "light"`, and persisted on next launch.
3. Selected “Holy, Holy, Holy” and clicked **Go live**:
   - typed command/event log recorded `select_song` then `use_song`;
   - service grew from 6 to 7 items with “Holy, Holy, Holy”;
   - 2 rendered song slides appeared in Preview and Programme;
   - Programme showed LIVE badge and “Fade” transition;
   - SQLite persisted the generated presentation and service item.
4. Verified window title “Live Psalms”, 1400×900 window size, Inter font
   registered without fallback warnings.
5. Sent `Ctrl+Q` through XTest: app exited, log recorded
   `application session ended` and `graceful shutdown accepted
   session_closed=true`, and SQLite `app_sessions.ended_at` was populated.

### Verification limits

- GUI interaction was verified under Xvfb/software Vulkan on Linux only.
- No physical Windows machine was available; Windows runtime verification is a
  later phase requirement (WASAPI/Media Foundation).
- Ticker/Media full workflows, presentation editor, Slide Settings sheet,
  legacy Electron import, unified Programme coordinator and GPUI secondary
  output windows are intentionally **not** claimed as complete in Phase 1;
  they are tracked in the Phase 0 matrix and subsequent phases.

---

## 6. Next phase (Phase 2) entry criteria

Phase 2 begins from this consolidated workspace:

1. Add versioned SQLite migrations for app/scene/broadcast/network/legacy-import
   metadata beyond schema v2, with checksummed migrations and backups.
2. Add safe read-only Electron data discovery/import (`localStorage`,
   `IndexedDB`, media vault, font vault, settings/presentations/studio data,
   project files), dry-run report, idempotency/version journal, resume and
   unsupported/corrupt reporting; never modify or delete Electron data.
3. Extend TOML config for broadcast/network/scene/output preferences with
   backward-compatible migrations and secret redaction.
4. Preserve `live-psalm-project` v1 and file-transfer round trips and exercise
   full restart/import persistence tests before moving to Phase 3 screen
   completion.
