# Live Psalm 2.0 — UI Fidelity Corrections

**Status:** correction pass complete for the Phase 1/2 scope; Phase 3 not started  
**Original reference:** `live-psalm` working tree at commit `ed036af`  
**Audit:** [UI_FIDELITY_AUDIT.md](UI_FIDELITY_AUDIT.md)  
**Visual report:** [UI_VISUAL_COMPARISON.md](UI_VISUAL_COMPARISON.md)  
**Date:** 2026-12-15

This document records what was actually changed in the Live Psalm 2.0
Rust/Slint UI to bring it back to the original Live Psalms interface. The
migration target was the original shell, visual language and interaction
pattern, not the Phase 2 module-based redesign. The Rust core and the typed
command/event boundary remain the authority for application state.

## 1. What was restored

### 1.1 Window and shell

- Window title restored to **Live Psalms**; default size 1400 × 900 and minimum
  size 1024 × 700, matching the original Electron window defaults.
- Removed the application menu bar and the invented Phase 2 sidebar/dashboard
  composition from the active UI.
- Restored the original five-part shell used by `App.tsx`:
  - 48 px header with original logo, service identity, centred command field,
    Outputs and More menus;
  - 300 px left library panel;
  - centre workspace with Preview, Program and Broadcast monitors;
  - 292 px Service panel;
  - 56 px production bar.
- The displayed program/audience/broadcast monitor area is three equal-width
  sections, as in the original `CenterWorkspace.tsx`, rather than three
  competing card layouts.
- Assets copied from the original project: `public/logo.png` and
  `public/icon.png` into `crates/ui/ui/assets/`.

Implementation: `crates/ui/ui/main.slint`,
`crates/ui/ui/components/{header-bar,library-panel,center-workspace,service-panel,bottom-bar}.slint`.

### 1.2 Design tokens and typography

- Added the exact original dark and light semantic colours, including
  background, foreground, card, popover, primary, secondary, muted, accent,
  destructive, live, preview, success, warning, border, input and ring.
- Restored the original radius scale: 2 px small, 4 px medium, 6 px large.
- Restored Inter as the only interface family. `Inter-Variable.ttf` and its
  SIL Open Font License were added under `crates/ui/ui/assets/fonts/`.
- Restored the original component conventions: compact controls, 45% disabled
  opacity, no gradients/glows/dark-surface decoration, shadows only on
  floating layers, original button sizes and icon sizes.
- All colours, radii and shared surfaces are centralised in
  `crates/ui/ui/theme.slint`; component files use semantic tokens instead of
  invented values.

### 1.3 Library panel

- Six original underline tabs restored: **Songs**, **Bible**, **Slides**,
  **Ticker**, **Media**, **Themes**.
- Songs: search, New song, song rows with title, author, copyright and
  section count, selection through the core command boundary.
- Bible: search/import controls in their original positions, translation and
  parallel selectors, books and chapter selectors, Whole chapter/Verses
  switch, book grid and selected reference text. Bible state still round-trips
  through the typed UI commands. Parallel translation is visibly unavailable
  in this phase instead of being faked.
- Slides/Presentations: compact presentation browser, row actions and search.
- Ticker and Media: original-tab layout, compact filter controls and media
  grids backed by core `SetMediaQuery`/selection commands where available.
- Themes: the five original preset cards are shown; applying a remote/theme
  pack is not part of the Phase 2 engine scope and is reported as unavailable.

Implementation: `crates/ui/ui/components/{library-panel,library-media,library-presentations,library-ticker,library-themes}.slint`.

### 1.4 Centre workspace

- Restored three equal monitors with section labels **PREVIEW**, **PROGRAM**
  and **BROADCAST**, multiline Preview footer, Clear state and Broadcast stage.
- Restored the operator row: Scenes, Backgrounds, Stage message, Pager, Pads,
  Auto-advance and Slides/List/Reflow switch, Slide settings.
- Restored the Scenes, Backgrounds, Stage message, Pager and Pads drawers.
  Scenes now exposes the Edit scene dialog in the original place.
- Restored the presentation item header and the slide grid/list/reflow
  surfaces, with selectable slide rows and Preview/Take-live affordances.
- Media, stage messages and live state continue to be read from the core
  snapshot; unavailable engine-backed transfers remain explicit.

Implementation: `crates/ui/ui/components/{center-workspace,scene-stage,scene-card,slide-canvas,media-card,media-shelf-item}.slint` plus the Rust projection in `crates/ui/src/lib.rs`.

### 1.5 Service panel and production bar

- Restored the 292 px Service panel with its 44 px header, **Add** and overflow
  controls, section headings, numbered rows, secondary detail lines, row menus
  and the footer hints.
- Restored the original production footer: Start stream, offline media-state
  telemetry, transition selector, timer/quick-timer group with 1m/5m/10m/Options,
  Screen label, and Black/Clear/Logo/Freeze actions.
- Stream/engine-unavailable actions now produce explicit warnings or disabled
  states; they do not claim to have started a real engine.

Implementation: `crates/ui/ui/components/{service-panel,service-item-row,bottom-bar}.slint`.

### 1.6 Presentation Editor

- Added a native full-screen `PresentationEditorView` in place of the Phase 2
  page: 48 px toolbar, collapsible 216 px slide navigator, centred canvas,
  304 px inspector and 28 px footer.
- Restored the toolbar grouping (back, title, Preview data, Library, undo/redo,
  insert controls, alignment, delete, zoom, File, Preview, Take live).
- Navigator slide previews are rendered with the native `SlideCanvas`
  component; the navigator can be collapsed and restored.
- Inspector includes the original Design/Layers split and Slide, Canvas, Text,
  Background sections. Slides and text remain native Slint elements.
- File menu is anchored to the toolbar in the original manner. Controls that
  depend on unavailable Phase 3 persistence/engine capabilities show notices or
  remain disabled rather than reporting success.

Implementation: `crates/ui/ui/views/presentation-editor.slint`,
`crates/ui/ui/components/{slide-canvas,app-menus,ui-input}.slint`.

### 1.7 Scene Editor

- Restored the modal-scale Scene Editor placed inside the 92vh/76rem original
  dialog envelope, with the source/action row, 208 px layer column, stage and
  256 px properties column, and detached Cancel / Save scene footer.
- The modal now fits within the window in the 1400 × 900 target and keeps the
  footer visible; the source toolbar wraps in the original row rather than
  pushing the dialog off-screen.
- The Scene Editor remains backed by the existing typed core patches for layer
  selection, lock/visibility, geometry, alignment and snapping. The stage is
  the in-memory session scene; Phase 2 scene persistence is still out of scope.

Implementation: `crates/ui/ui/main.slint`, `crates/ui/ui/views/scene-editor.slint`,
`crates/ui/ui/components/{scene-stage,layer-row,resize-handle}.slint`.

### 1.8 Shared overlays and dialogs

- **Settings:** 840 px dialog, 180 px navigation, seven original tabs:
  Church profile, Display and transitions, Input & Output, Bible and library,
  OBS and network, Hotkeys, System and backup. Light/Dark theme changes are
  functional through the core command boundary; remaining engine/settings
  controls show disabled or preview states.
- **Broadcast & Streaming Setup:** 3xl-width dialog (768 px), header, status
  strip, Recording, Destination, Quality and Look sections, plus disabled Test
  connection / Go live actions with an explicit ffmpeg/engine explanation.
- **Global Search:** 2xl-width dialog (672 px), 512 px max height, grouped
  Songs/Media results, footer keyboard hints and click-outside close. Search is
  core-backed for songs and media. The input is deliberately not programmatically
  focused when the overlay opens: focusing this conditional overlay's
  `TextInput` (including after a deferred timer) suppresses the overlay's first
  paint in the current Slint software renderer. The user clicks the field and
  then types; Ctrl/Cmd+K still opens the dialog.
- All overlay scrims use the original 60% black token and keep native keyboard
  and pointer interaction.

Implementation: `crates/ui/ui/components/{settings-modal,streaming-modal,search-modal,app-menus}.slint`.

### 1.9 Core and state integration

- Window defaults/minimum were restored in `crates/app-config/src/lib.rs`
  (1400 × 900 default, 1024 × 700 minimum).
- Starter workspace selection now lands on the welcome presentation and its
  slide/service entry, so the restored shell opens on the same content the
  original default workspace described.
- The Rust projection in `crates/ui/src/lib.rs` now supplies the original
  library row models, presentation slide rows, centre item metadata, Bible
  selectors, Service index labels and display capability status.
- All UI mutations still pass through `AppCommand`; state updates are applied
  by the Rust actor and rendered from confirmed `AppEvent` snapshots. No mutable
  domain state was introduced in Slint.

## 2. Interaction coverage

The restored shell uses native Slint controls for:

- library tab switching, song search and row selection, Bible selectors and
  chapter/verse browsing, presentation selection, media filters and selection;
- Preview/Program/Broadcast selection states, slides/list/reflow switching,
  drawers and slide actions;
- Service Add/More menus, service rows and section headings;
- header command field and Outputs/More menus; anchored dropdown menus;
- production bar stream/override actions, timer display and notices;
- Presentation Editor navigator collapse/restore, tabs, File menu and editor
  toolbar actions;
- Scene Editor layer/property controls, selection, nudge/align/snap and modal
  cancel/save feedback;
- Settings tab navigation and theme selection; Streaming and Search dialogs;
- tooltips, context menus (where the original components expose them), focus
  restoration after overlays close, and the original single-key operator
  shortcuts plus Ctrl/Cmd+K, Escape and Ctrl/Cmd+Q when the window has focus.

Keyboard shortcuts were verified in the Rust UI tests where they cross the
command boundary and through synthetic X11 key events in the headless
environment. Mouse interaction in Xvfb sometimes required an explicit window
focus click because the headless display has no window manager; this is a test
environment artifact, not an application shortcut.

## 3. Verification

Commands run from the repository root with the workspace toolchain and the
native build dependencies available:

```text
cargo test --workspace
cargo build -p live-psalm
```

Results for this correction pass are recorded in [PROJECT_STATUS.md](PROJECT_STATUS.md).
The final run completed the workspace test suite successfully and built the
native Linux application. No Windows build was possible in this environment.
The visual comparison and the limitations of the evidence are in
[UI_VISUAL_COMPARISON.md](UI_VISUAL_COMPARISON.md).

## 4. Residual deviations and explicitly unsupported features

The following are not presented as completed fidelity. They are either Phase 3
engine work or intentionally unavailable preview behaviour:

1. **Original Electron application was not executed.** The repository contains
   no installed `node_modules`; no original UI screenshots were present. The
   comparison uses original source, Tailwind/CSS tokens, design-system notes and
   shipped assets. The captured "before" images are the Phase 2 custom UI, not
   original-app screenshots.
2. **Engine-backed operations remain unavailable.** Broadcast/streaming,
   recording, display output routing, audio, OBS/NDI/WebSocket integrations,
   NDI and timer countdown do not have engine implementations in this phase.
   Their controls are disabled or report the exact unavailable state.
3. **Settings are partly preview-only.** Theme selection is wired through the
   core; most other settings remain preview fields or disabled integrations.
   The System theme option remains disabled.
4. **Search scope is narrower than the full original command palette.** Songs
   and media are core-backed. Scripture/service result groups, Bible-reference
   parsing and global command execution are not implemented yet. The dialog
   keeps the original header and reference-style placeholder, but its footer
   and actual result groups expose only the implemented song/media scope. This
   remains a functional deviation from the original global search.
5. **Presentation Editor inspector is a structural restoration, not the full
   original editing engine.** Slide selection and rendering are native; several
   insert/edit/undo/redo actions are disabled or show explicit notices, and
   most inspector fields are not yet persisted through the core.
6. **Scene Editor internals still reuse the Phase 2 editor controls.** The modal
   dimensions, layer/stage/property proportions, source row and footer are
   restored, but portions of the dense internal inspector still carry Phase 2
   control styling and 9–10 px captions rather than a line-for-line original
   React port.
7. **Service-item linkage to the centre presentation is partial.** The starter
   workspace aligns the selected service entry with the welcome presentation,
   but arbitrary service rows do not yet switch the centre presentation model.
8. **Themes, media and ticker previews are schematic.** The five theme cards,
   media thumbnails and ticker content use native schematic representations
   rather than the original browser-rendered assets/theme packs.
9. **No shell panel dragging is exposed.** The original shell's panels are
   fixed 300/292 px; the original `resizable` primitive exists in the source
   tree but was not used by the original shell. The Presentation Editor's
   navigator collapse is implemented.
10. **Search is not autofocused.** Ctrl/Cmd+K opens the dialog, but the user
    must click the search field before typing. Programmatic `TextInput.focus()`
    on this conditional overlay suppresses its first paint with the current
    Slint software renderer; the visible-and-typable behavior was chosen over an
    invisible autofocused dialog.
11. **Windows build not verified.** The Rust/Slint code is platform-neutral and
    the original window dimensions/minimums are configurable, but a Windows
    toolchain was not available here.

## 5. Phase boundary

Phase 3 (production engines, complete persistence, output windows and
engine-backed settings) has **not** been started and this correction does not
start it automatically.


## 6. Phase 3.5 correction pass (2026-12-15)

This pass came after the Phase 3 content engine was implemented. Its goal was
not to redesign the shell, but to bring the active Slint UI up to the same
functional level as the Rust content workspace and to remove the naming and
wiring defects recorded in [`FUNCTIONAL_PARITY_AUDIT.md`](FUNCTIONAL_PARITY_AUDIT.md).

### 6.1 Architecture and naming

- The content domain type `Slide` was renamed to `PresentationSlide` throughout
  `crates/content`, the renderer, the app-state projection, commands and tests.
  User-visible slide names/strings were restored to "Slide N" after the
  mechanical rename.
- New `SlideSettings`, `SlideSettingsScope`, `SlideStyleOverrides`, `SlideStyle`
  and `SlideStyleSet` types model the independent All/Bible/Songs style scopes.
  Slide Settings is stored in content workspace metadata, never in the theme
  library.
- `PresentationSettings` (per-presentation defaults) and
  `PresentationSlide::auto_advance_seconds` were added with backward-compatible
  serde defaults. Presentation settings are independent from Slide Settings.
- The content read model now projects slide settings, resolved styles per
  scope, active theme, filtered presentation ids, Bible whole-chapter/parallel
  state, search hits, service lists/templates and selected ids.
- Commands added for typed workflows: `SaveSong`, `UseSong`, `UseBiblePassage`,
  `SetBibleWholeChapter`, `SetBibleParallel`, `SetBibleSearch`,
  `SetActiveTheme`, `UpdateSlideSettings`, `ResetSlideSettings`,
  `DuplicateService`, `DuplicateServiceItem`, `UpdateServiceItemFields`,
  `ApplyServiceTemplate`, `ClearServiceItems`, `SetPresentationQuery`,
  `Refresh` and path-based library file actions.

### 6.2 New and corrected Slint surfaces

- `components/slide-settings.slint` — dedicated Slide Settings sheet with scope
  selector, live style preview, typography/colour/case/bold/shadow, size,
  alignment, bands, line-height, letter-spacing and scoped reset.
- `components/song-editor.slint` — original title/artist/author/lyrics editor,
  section heading shortcuts, lyrics-file load, and the three save destinations.
- `components/service-manager.slint` — service selection, create/duplicate/
  delete, details editing and template loading.
- `components/service-item-editor.slint` — title, detail, duration, cue and
  operator notes editing for an existing service item, without dropping its
  linked source.
- `components/confirm-dialog.slint` — reusable destructive confirmation for
  songs, presentations, services, items and clearing service items.
- `components/file-dialog.slint` — path-based native import/export dialog for
  project, presentation, song collection, Bible package and lyrics files.
- `components/sermon-modal.slint` — sermon outline stored as selected service
  notes, replacing the former placeholder.
- `components/library-panel.slint` — real Songs and Bible workflows: search,
  create/edit/delete/add/go-live, primary/parallel translation, whole-chapter
  and verse-range selection, search hits, import/export and passage actions.
- `components/library-presentations.slint` — real search, New, Add to service,
  Edit, Duplicate, Delete and Export.
- `components/library-themes.slint` — real theme rows and active theme apply.
- `components/service-panel.slint` — row click previews (headers select only),
  double-click previews and takes live, context menu wired to preview/edit/
  duplicate/move/remove.
- `components/app-menus.slint` — Add/More menus wired to typed service commands,
  real templates and manage-services action.
- `components/center-workspace.slint` — real Preview/Program rendered frames;
  Program black/clear/restore/take-live; disabled out-of-scope scene calls
  instead of success-like notices; Slide settings opens the style sheet.
- `components/bottom-bar.slint` — real Program black/clear/restore, functional
  local countdown timer, and an explicitly disabled streaming transport.
- `views/presentation-editor.slint` — speaker notes and auto-advance fields;
  unsupported zoom/layout buttons disabled with truthful tooltips.
- `components/header-bar.slint` — saved-state identity, actual service title's
  subtitle and display count.
- `components/search-modal.slint` — no longer labels library search as Phase 2
  preview.

### 6.3 Behavioural corrections verified by tests

- Save & add to service and Save & go live are transactional through the
  content workspace; current service and Program state stay consistent.
- Song-to-presentation conversion now follows the original service-slide
  workflow: four lyric lines per slide, no extra title slide, top/main/footer
  bands, resolved song Slide Settings.
- Bible conversion defaults to one verse per slide with reference and
  translation bands, matching the original service workflow. Optional grouped
  verses and a reference slide remain available through `BibleFormatOptions`.
- Bible whole-chapter mode selects verse 1 through the final verse; choosing a
  verse or explicit range collapses it to the explicit selection.
- Parallel translation state survives disabling and translation changes; a
  primary translation can never also be the parallel translation.
- Service templates hydrate Song/Bible/Presentation items from the live content
  library so they can be launched immediately.
- The file dialog uses explicit paths and reports real I/O/validation errors;
  it does not claim a native file chooser exists.
- Preview/Program monitor frames come from the same native renderer used for
  real output windows, so the operator sees multi-element slides, backgrounds,
  images and configured typography rather than a single-text approximation.

### 6.4 Verification artifacts

- `PHASE_3_5_TEST_REPORT.md` records the final Linux build, clippy, test,
  browser-dependency and smoke results and the exact residual limitations.
- UI tests cover the restored accessibility labels, the New song modal and the
  fact that Slide Settings opens the style sheet without opening the
  Presentation Editor.
- Windows GNU cross-compilation is attempted and recorded separately in the
  test report; it is not inferred from Linux success.

### 6.4 Visual verification captures

Representative Xvfb interaction captures are stored under
[`docs/phase-3.5/screenshots/`](docs/phase-3.5/screenshots/): main shell,
song editor, Slide Settings, Bible tab, Themes tab and the Service More menu.
They are evidence for the restored layouts and for the separation of **Slide
Settings** from Presentation Slides.

### 6.5 Residual corrections explicitly not claimed

The Phase 3.5 pass does not claim complete feature parity for original
Phase 4/engine work (media import and decoding, ticker output, streaming
transport, OBS/NDI, audio devices, scene source creation and multiview), nor
for presentation layout presets, canvas zoom/grid/snap and shape objects. These
remain visible as disabled or unavailable where they could otherwise mislead
the operator. A full per-display output assignment dialog and live draft slide
preview inside the song editor are also not implemented.
