# Live Psalm 2.0 — Project Status

**Date:** 2026-12-15  
**Current phase:** Phase 3.5 production-parity pass (presentation, songs, Bible,
Slide Settings, service planning, Preview/Program, UI wiring, persistence,
Linux/Windows verification)  
**Next phase:** not started. Media decoding/import, streaming, OBS/NDI,
audio/video devices, ticker output and scene-source engines remain outside this
phase.

Live Psalm 2.0 is a native Rust + Slint desktop application for Windows and
Linux. It has no Electron, Chromium, Tauri, WebView, HTML/CSS/JS UI, browser
API or HTTP IPC bridge. The original Electron application remains under
`live-psalm/` as the reference implementation and is excluded from the Rust
workspace.

## 1. Implemented foundation (Phases 1–3)

- Rust workspace with central `app-core` actor, typed commands, immutable
  snapshots, events, SQLite storage, TOML configuration, logging and native
  platform adapters.
- Restored Live Psalms shell: header, library tabs, Preview/Program/Broadcast
  monitors, Service panel, production bar, presentation editor, scene editor,
  settings, streaming and search overlays.
- Persistent presentation documents with slides, backgrounds, text/image/video
  references, formatting, transitions, themes, undo/redo, clipboard, selection
  and validation.
- Song library with sections, arrangements, metadata, search, import/export and
  conversion; offline Bible library with bundled public-domain ASV/BSB,
  passages, ranges, search and licence-aware import/export; service plans with
  templates, items, ordering, notes and launch.
- Native renderer using tiny-skia/ab_glyph/fontdb; independent Preview/Program
  states; black/clear/restore; native output windows; X11 RandR and Windows
  display enumeration.
- SQLite schema v2 with incremental content records; portable
  `live-psalm-project` v1 and licence-aware Bible export.

## 2. Phase 3.5 corrections

- Added an explicit **SlideSettings** model with independent All/Bible/Songs
  overrides and active theme. `PresentationSlide` and `PresentationSettings`
  are separate from Slide Settings. Removed ambiguous presentation-slide
  identifiers from the content domain and renamed legacy studio projection
  types (`StudioPresentation`, `StudioSlide`) and Slint row types.
- Added a dedicated Slide Settings sheet. The previous control that opened the
  Presentation Editor now opens this style sheet; presentation slide/object/
  notes editing remains in the Presentation Editor.
- Completed shell UI workflows for songs (New/Edit/Delete/Add/Go live and the
  original editor with lyrics, section shortcuts, file load and three save
  destinations), Bible (search, primary/parallel translations, whole chapter,
  verse/range selection, Preview/Add/Go live, translation import/export), and
  services (Service Manager, real Add/More menus, templates with linked library
  sources, item editor, duplicate/move/remove/preview and clear/delete
  confirmations).
- Wired the presentation library to real content: search, New, Add to service,
  Edit, Duplicate, Export JSON, Import JSON and Delete.
- Applies resolved Slide Settings when generating song and Bible slides. Song
  and Bible conversion now reproduces the original service-slide shape: no
  extra title slide, four lyric lines per song slide, one Bible verse per slide,
  and top/main/footer reference bands with the configured font, colour, size,
  case, alignment and band visibility.
- Preview and Program monitors render native frames from the authoritative
  runtime snapshots, cached by content fingerprint. Program black, clear,
  restore, Take live, next/previous and transitions are real.
- Added speaker notes and auto-advance editing to the Presentation Editor
  inspector (presentation settings are stored with the document).
- Added path-based project/presentation/song/Bible/lyrics file transfers,
  confirmation dialogs, a functional local countdown timer and a sermon-outline
  modal backed by the selected service notes.
- Fixed the legacy projection so designed presentation slides keep the original
  first-text monitor projection, while generated band slides select the main
  band; fixed the Windows platform adapter to compile with windows-sys 0.61.
- Removed or disabled misleading Phase 2 placeholder actions in the target
  workflows. Disabled controls for out-of-scope engines carry truthful
  tooltips rather than reporting success.

## 3. Verification

The current pass is verified through:

```text
./scripts/check-no-browser-deps.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p live-psalm
SLINT_BACKEND=winit-software ./scripts/smoke-linux.sh
cargo check --workspace --target x86_64-pc-windows-gnu
cargo build -p live-psalm --target x86_64-pc-windows-gnu
```

See [`PHASE_3_5_TEST_REPORT.md`](PHASE_3_5_TEST_REPORT.md) for exact test counts,
toolchain details and the Windows executable check result. The Linux installer
is rebuilt from the same source when the release build is run;
`scripts/build-linux-deb.sh` remains the packaging entry point.

The local verification host needs fontconfig development files for Slint. They
were supplied under `/tmp/localdeps` for this run (not committed). Standard CI
installs `pkg-config` and `libfontconfig1-dev`.

Final Phase 3.5 results: `cargo test --workspace` passed 155 tests in 28 suites;
strict clippy and formatting passed; the no-browser guard passed; the Linux
debug application built and passed the Xvfb smoke test; the Windows GNU
workspace check passed and the final debug Windows executable built
successfully with the MinGW-w64 toolchain. A native Windows desktop run and
two-physical-display verification were not available on this host.

## 4. Documentation

- [Functional parity audit](FUNCTIONAL_PARITY_AUDIT.md)
- [UI fidelity audit](UI_FIDELITY_AUDIT.md)
- [UI fidelity corrections](UI_FIDELITY_CORRECTIONS.md)
- [Phase 3.5 test report](PHASE_3_5_TEST_REPORT.md)
- [Bundled Bible provenance](crates/content/assets/bible/README.md)
- [Installer guide](docs/phase-3/INSTALLER.md)

## 5. Deliberate boundaries and residual work

- Media import/decoding/management, ticker output, streaming transport,
  OBS/WebSocket, NDI, audio/video device enumeration, scene-source creation and
  multiview are later-phase engine work.
- Presentation layout presets, shape objects, canvas zoom/grid/snap, and the
  full image crop/border/radius inspector are not implemented.
- Slide Settings controls scoped projected style; per-slide object content,
  geometry, backgrounds and notes remain in the Presentation Editor.
- The song editor does not show a live draft slide inside the modal; generated
  slides are available in Preview after saving.
- Output role toggles remain in the header Outputs menu; there is no per-display
  resolution/aspect chooser.
- File import/export uses a path dialog, not a native file-picker dialog.

No feature is marked complete solely because a control exists. Disabled or
unavailable advanced controls are explicitly identified above and in the UI
fidelity documents.
