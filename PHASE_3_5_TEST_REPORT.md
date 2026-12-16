# Live Psalm 2.0 — Phase 3.5 Test Report

**Date:** 2026-12-15  
**Scope:** production-parity pass for presentations, Slide Settings, songs,
Bible, service planning/execution, Preview/Program, outputs, persistence,
UI wiring and Linux/Windows builds.  
**Reference:** original Electron/React application in `live-psalm/` at commit
`ed036af`.  
**Phase 4:** not started.

## 1. Environment

| Item | Value |
| --- | --- |
| Host OS | Ubuntu Linux (x86_64) |
| Rust | 1.100.1, edition 2024 |
| UI | Slint 1.19.1, native winit-software backend for Xvfb smoke |
| Core storage | SQLite schema v2 |
| Linux renderer | tiny-skia / ab_glyph / fontdb; no browser or WebView |
| Windows target | `x86_64-pc-windows-gnu` toolchain plus MinGW linker is installed on this host |
| Local fontconfig workaround | `pkgconf` and `libfontconfig-dev` are extracted under `/tmp/localdeps` for this host only; not committed and not required by normal CI with system development packages |

Commands requiring Slint native build ran with `PKG_CONFIG_PATH` and
`LD_LIBRARY_PATH` pointing at `/tmp/localdeps/usr/lib/x86_64-linux-gnu`.
`SLINT_BACKEND=winit-software` is used for the headless Linux smoke test.

## 2. Automated verification

All commands were run from the repository root.

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` | passed |
| `./scripts/check-no-browser-deps.sh` | passed |
| `cargo clippy --workspace --all-targets -- -D warnings` | passed on the final Phase 3.5 source |
| `cargo test --workspace` | **155 passed, 0 failed** in 28 suites, including doc tests (final frozen-source Linux run) |
| `cargo build -p live-psalm` | passed (debug native binary) |
| `SLINT_BACKEND=winit-software ./scripts/smoke-linux.sh` | passed (real native window under Xvfb; persisted config, schema-v2 DB, session and clean shutdown) |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | passed after correcting the Windows monitor import and `LPARAM` usage |
| Windows executable build (`cargo build -p live-psalm --target x86_64-pc-windows-gnu`) | **passed** (debug PE32+ executable generated with MinGW linker; see section 5) |

### Test coverage added or updated in Phase 3.5

- **Slide Settings** (`content::slide_settings` tests and
  `phase35_workflows::slide_settings_are_scoped_and_survive_reload`): global,
  Bible and song scopes resolve independently, defaults are original section
  sizes, invalid values are rejected, reset works, and settings survive a
  record round trip.
- **Song editor and conversion**
  (`phase35_workflows::song_editor_parser_and_usage_actions_preserve_original_workflow`)
  plus the existing song tests: original section-heading/blank-line parser,
  section-ID preservation for lyric-only edits, Save & add / Go live service
  linkage, and service-band slide layout with no extra title slide.
- **Bible workflow**
  (`phase35_workflows::bible_search_whole_chapter_parallel_and_live_workflow`):
  whole-chapter selection, parallel translation, keyword search, one-slide-per-
  verse generation, add-to-service and Program send.
- **Service workflow**
  (`phase35_workflows::service_templates_hydrate_sources_and_service_operations_work`):
  template source hydration, launch of a linked template item, item duplicate,
  service duplicate and clear-items.
- **File transfers** (`phase35_workflows::library_file_transfers_round_trip_through_disk`):
  presentation JSON, song collection and Bible package path round trips.
- **UI separation** (UI unit tests): the **New song** button opens the song
  editor and emits no domain command; **Slide settings** opens the style sheet
  and never opens the Presentation Editor; the real theme rows are projected.
- Existing Phase 3 workflow tests were updated where conversion output changed
  to match the original service-slide semantics, and the legacy slide
  projection was adjusted so designed presentation slides keep their original
  first-text projection while generated song/Bible band slides select the main
  band.

## 3. Functional verification checklist

| Area | Verified behaviour |
| --- | --- |
| Presentation management | Create, search, open, duplicate, delete, add to service and native JSON import/export are wired; SQLite persistence and reload tests pass. |
| Presentation Slides | Add/duplicate/delete/reorder/select/undo/redo/copy/paste and editing commands covered by existing Phase 3 tests; division from Slide Settings covered by UI test. |
| Slide Settings | Global/Bible/song overrides, resolution and reset tested in core; dedicated sheet present and separate from Presentation Editor. |
| Song Library / Editor | New, search, edit, delete protection, add to service, go live, parse lyrics, section shortcuts and original three save destinations are implemented and tested. |
| Bible Library / passage selection | Primary and parallel translations, whole chapter, verse/range selection, search, import/export, Preview, Add and Go live are implemented and tested. |
| Service Manager / planning | Service/template management, real Add menu, item editor, duplicate/move/remove, preview and linked-source launch are implemented and tested. |
| Preview / Program | Independent runtime state, send, advance, black, clear, restore and native rendered monitor frames are wired; existing runtime tests pass. |
| Outputs | Native X11/Windows display enumeration, assignment/recovery logic and native output-window rendering remain covered by platform/runtime tests and Linux smoke. |
| Persistence / project | SQLite schema v2, incremental records, portable project import/export and library file paths are implemented; tests cover restart/reload and licence-aware Bible export. |
| Navigation / general UI | Real theme rows, real service title, saved status, no Phase 2 notices in target workflows, accessible labels for new controls. |
| Settings / configuration | Active theme and Slide Settings persist in content metadata; advanced device/streaming/scene settings remain explicitly unavailable and are listed below. |

## 4. Linux runtime checks

The final Linux debug build completed successfully, and the native Xvfb
smoke test passed on the frozen Phase 3.5 source:

```text
cargo build -p live-psalm                         # Finished `dev` profile
SLINT_BACKEND=winit-software ./scripts/smoke-linux.sh
Native launch smoke test passed.
  structured log: live-psalm.jsonl.2026-12-16
  config: created and valid
  session: opened and closed in SQLite
```

The main shell, Song Editor, Slide Settings, Bible library, Themes library
and Service More menu were also launched interactively under Xvfb and
screenshotted after mouse interaction. Six representative captures are stored
in [`docs/phase-3.5/screenshots/`](docs/phase-3.5/screenshots/):
`phase35-main-shell.png`, `phase35-song-editor.png`,
`phase35-slide-settings.png`, `phase35-bible.png`, `phase35-themes.png` and
`phase35-service-menu.png`. The capture run verified that:

- the main shell displays the actual service title and `1 screen` on the
  local Xvfb display;
- **New song** opens the song editor with all original fields and the three
  save destinations;
- **Slide settings** opens the right-hand style sheet, not the Presentation
  Editor, and its controls fit without horizontal clipping;
- the Bible tab exposes search, primary/parallel translation, whole-chapter/
  verses, import/export and Preview/Add/Go live;
- the Themes tab lists real presets and marks the active theme;
- the Service More menu contains real management, template, clear and delete
  actions.

The screenshots contain the X11 pointer where it happened to be at capture
time; it is not an application element.

## 5. Windows verification

- `cargo check --workspace --target x86_64-pc-windows-gnu` passed after two
  Windows adapter errors were fixed in `crates/platform/src/windows.rs`:
  `MONITORINFOF_PRIMARY` is imported from
  `Win32::UI::WindowsAndMessaging` (the required feature was enabled), and
  `LPARAM` is an `isize` type alias, not a tuple constructor.
- `cargo build -p live-psalm --target x86_64-pc-windows-gnu` then completed
  successfully using the user-local MinGW-w64 toolchain. The resulting
  `target/x86_64-pc-windows-gnu/debug/live-psalm.exe` is a PE32+ x86-64
  executable (20 sections). The build required MinGW `dlltool` on `PATH` and
  the GNU linker selected through
  `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER`.
- The final `cargo build -p live-psalm --target x86_64-pc-windows-gnu` on the
  Phase 3.5 freeze completed in 9m 15s and produced a 681 MB debug
  `live-psalm.exe` (PE32+ x86-64, 20 sections).
- The Windows release executable and a native Windows desktop run were not
  available in this environment. The source contains
  `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` so release
  builds use the Windows GUI subsystem; that path should be confirmed by the
  Windows CI job or a native Windows build. Runtime display enumeration and
  output-window behavior still require native Windows verification.

## 6. Deliberate limitations

These are Phase 4/engine items or residual parity gaps, not claimed as complete:

- Streaming transport, OBS/WebSocket, NDI, audio/video device enumeration,
  media import/decode, ticker output and production scene-source creation are
  not implemented.
- Presentation layout presets, shape objects, canvas zoom/grid/snap, and full
  image crop/border/radius controls are not implemented. Unsupported editor
  buttons are disabled instead of reporting false success.
- Slide Settings is a scoped style sheet; per-slide object content, geometry,
  backgrounds and notes are edited in the Presentation Editor. The original
  sheet's embedded slide text/background/notes fields are therefore not all
  duplicated in Slide Settings.
- Song editor draft slides are not previewed inside the modal; generated slides
  are available in Preview immediately after saving.
- Output assignment UI remains the Outputs menu with discrete Audience/Stage
  role toggles; there is no per-display resolution/aspect chooser.
- The file dialog uses an absolute path field rather than a native file-picker
  dialog; I/O and validation failures are reported.
- Manual Windows and two-physical-display verification were not possible here.

## 7. Final result

Phase 3.5 is implemented for the audited presentation, song, Bible, Slide
Settings, service, Preview/Program, persistence, file-transfer and Linux UI
workflows. The final Linux run passed 155 tests across 28 suites, strict clippy,
formatting, browser-dependency guard, debug build and Xvfb smoke. The Windows
GNU workspace check and final debug executable build also passed. The remaining
limitations are explicitly listed in section 6 and in
`FUNCTIONAL_PARITY_AUDIT.md`; this report does not claim parity for those
later-phase engine areas.
