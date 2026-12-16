# Live Psalm 2.0 — Phase 3 Test Report

**Date:** 2026-12-15  
**Host:** Linux x86_64 development container  
**Toolchain:** rustc/cargo 1.100.1, Slint 1.19.1  
**Configuration:** default Cargo workspace features; `SLINT_BACKEND=winit-software` for GUI/smoke checks

## 1. Commands and results

| Check | Command | Result |
| --- | --- | --- |
| Browser/runtime dependency guard | `./scripts/check-no-browser-deps.sh` | **Passed** — no browser runtime, WebView, web frontend or HTTP/network IPC bridge |
| Formatting | `cargo fmt --all -- --check` | **Passed** |
| Lint, all targets, warnings as errors | `cargo clippy --workspace --all-targets -- -D warnings` | **Passed** |
| Workspace tests | `cargo test --workspace` | **Passed — 142 tests, 0 failed** |
| Linux application build | `cargo build -p live-psalm` | **Passed** |
| Headless GUI smoke | see §4 | see §4 |
| Windows build/tests | not available in this environment | **Not run** |

## 2. Test breakdown

| Crate / target | Tests passed |
| --- | ---: |
| `app-commands` unit tests | 12 |
| `app-config` unit tests | 10 |
| `app-core` unit tests | 0 |
| `app-core` integration (`core_lifecycle.rs`) | 7 |
| `app-events` unit tests | 6 |
| `app-logging` unit tests | 3 |
| `app-state` unit tests | 11 |
| `content` unit tests | 38 |
| `content` integration (`phase3_workflows.rs`) | 5 |
| `live-psalm` binary unit tests | 4 |
| `platform` unit tests | 9 |
| `render` unit tests | 10 |
| `storage` unit tests | 10 |
| `ui` unit tests | 10 |
| `ui-models` unit tests | 7 |
| **Total** | **142** |

All documentation test targets executed with zero tests and passed.

## 3. Coverage against the Phase 3 test requirements

### Presentation editing

`content::editor::tests` and `content/tests/phase3_workflows.rs` cover:

- construction, validation and stable selections;
- add/duplicate/delete/reorder slides and undo/redo;
- multi-selection of slides and elements;
- element insertion (text, image, video reference), formatting, bounds,
  nudge, visibility/lock, copy/paste with fresh ids;
- slideshow background/transition/theme/metadata edits;
- failed operations leave history and document unchanged;
- persistence round trip through `ContentRecord` values and explicit equality
  of the reconstructed presentation, including element formatting and video
  metadata.

`app-commands` verifies the command boundary applies editor actions, persists
the resulting documents to SQLite and emits `ContentChanged`.

### Slide navigation

`content::runtime::tests` and `ui` tests cover Preview selection, stepping,
hidden-slide skipping, direct Program switching, Program previous/next and
studio selection via accessibility actions.

### Save/load and restart survival

- `storage` tests verify schema v2 migration, content document round trips,
  incremental upserts/deletes, atomic batching and backup of a v1 database
  during upgrade.
- `app-core` integration `content_survives_a_core_restart` creates a
  presentation, adds a slide through the editor command, shuts the core down,
  boots a new core on the same data directory and asserts the presentation,
  slides and legacy studio projection are restored.
- `app-commands` reconstructs a workspace from stored records after a sequence
  of edits and copy/paste.

### Song conversion

`content::song::tests` cover validation, arrangement repeat expansion, default
arrangements, search/filter queries, collection export/import and format
rejection, lyric splitting at stanzas/four-line limits, theme styling, and
song-to-presentation title/credit and slide generation. Workspace workflow tests
also convert a song and verify the resulting presentation opens in Preview.

### Bible passage selection

`content::bible::tests` cover selection and inclusive ranges, invalid ranges,
book/chapter switching, translation switching with fallback, active/all search
with limits, search scope precedence, formatting with reference/attribution
slides and verse/character chunks, licence-gated export, package import
validation/duplicates, and the bundled public-domain 66-book corpora.

### Service ordering

`content::service::tests` cover template instantiation with fresh ids,
add/move/reorder/remove, invalid item validation, notes and duration totals,
selection repair after delete and built-in template protection. Workspace
tests exercise service creation, item reorder, song item update, launch and
reload. `app-commands` verifies service item launch through the command path.

### Preview/Program synchronization

`content::runtime::tests` assert Preview and Program remain independent after
send, Program advancement, direct switching and Preview changes; transition
selection; black/clear/restore; Program revision changes; and output plans for
audience and stage referencing the same Program revision. App command tests
verify Preview index does not move when Program advances.

### Multiple displays and outputs

- Renderer tests verify output-plan rendering for audience and stage, black
  and cleared distinctions, resolution and aspect-ratio layout, letterboxing,
  and stage current/next/notes composition.
- Runtime tests verify two displays with audience and stage assignments, plan
  revision consistency, disconnect (assignments retained, plan removed) and
  reconnect automatic recovery.
- Workspace workflow tests repeat assignment/disconnect/recovery using public
  workspace APIs.
- The restored header output menu toggles assignments through command actions;
  native Slint output windows are created only when an assignment is active.

### Project portability

`content::project::tests` verify project JSON round trip, media reference
extraction/deduplication, licence-omitted translations with no smuggled verse
text and a licence error for tampered packages, invalid format/version,
missing theme references, dangling service references and project file I/O.
Workspace tests export a project with a custom presentation, service and Bible
passage and import it into a second seeded workspace, then verify content,
service references and idempotent skip-conflict import. App command tests
verify `ExportProject` returns a `live-psalm-project` document and
`ImportProject` applies a changed presentation title.

### Native rendering

`render` tests assert frame dimensions and RGBA buffers, background and text
pixels, formatting/geometry changes altering output, aspect-ratio letterbox
geometry, transparent versus black frames, fade/push/cut transitions, stage
composition with/without current/next, empty-slide background rendering and
output-plan rendering. Font tests verify bundled Inter registration, fallback
for unknown families and missing-file errors.

### UI integration

`ui` tests verify navigation, theme dispatch, accessible library navigation,
command-field dispatch, disabled undo behavior (now a real disabled action when
history is empty), restored studio projection from the core snapshot and song
selection through the callback boundary. `app-commands`/`app-core` integration
tests verify the legacy presentation/slide/Bible command surface is backed by
the durable content workspace and emits the new content event.

## 4. GUI smoke

Command:

```bash
SLINT_BACKEND=winit-software ./scripts/smoke-linux.sh
```

Result: **Passed** (`Native launch smoke test passed`). The real Slint window
was created under Xvfb, the core reported ready and clean shutdown, the
structured log contained the expected startup/ready/visible/session-end/stop
records, a valid configuration was created, and the SQLite session was opened
and closed. The smoke run exercised the Phase 3 bootstrap path including
schema v2 migration, first-run content seeding, display enumeration in the
headless session and graceful output-window shutdown (no output assignment was
present in the fresh smoke data directory).

## 5. Environment limitation

The development container did not include `pkg-config` or the fontconfig
development metadata expected by Slint's Linux font backend. Verification used
a locally extracted `pkgconf`, `libfontconfig-dev` header/`.pc` metadata and a
linker symlink outside the repository; no environment-specific path or wrapper
is committed. CI installs `pkg-config` and `libfontconfig1-dev` directly.

## 6. Not verified here

- Windows compilation, Windows tests and Windows display enumeration
  (`EnumDisplayMonitors`/`GetMonitorInfoW`). The code is guarded behind
  `cfg(target_os = "windows")` and depends on the Windows CI job.
- A physical second monitor and OS-level fullscreen placement. Multi-display
  behavior is tested at the state/plan layer; actual monitor placement depends
  on the windowing system and was not exercised with two physical displays.
- Interaction with real third-party copyrighted Bible translation packages.
  Licence enforcement is tested with synthetic metadata.
- Audio/video playback, media graph, broadcasting, recording and NDI — all
  explicitly outside Phase 3.
