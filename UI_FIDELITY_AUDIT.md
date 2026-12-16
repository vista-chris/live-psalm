# Live Psalm 2.0 — UI Fidelity Audit

**Status:** Phase 1/2 correction pass complete; Phase 3.5 functional and UI restoration pass recorded in section 8  
**Original reference:** `live-psalm` working tree at commit `ed036af`  
**Audited implementation:** Phase 1 + Phase 2 + Phase 3/3.5 Rust/Slint UI in this workspace  
**Date:** 2026-12-15

This audit treats the original Live Psalms source, CSS tokens and assets as the
primary reference. Phase 2 had already been implemented as a new module-based
desktop shell; that design is **not** the migration target. The objective is a
technology migration that preserves the original interface, visual identity,
layouts, interaction patterns and experience.

No original UI screenshots were present in the repository. The comparison
therefore relies on the original markup, Tailwind classes, CSS variables,
design-system notes and shipped image assets. The Electron application was not
used to invent a new look.

## 1. Reference sources inspected

### Design system and tokens

- `live-psalm/docs/design-system.md` — product character, typography roles,
  icon rules, spacing rhythm, component states, density.
- `live-psalm/src/index.css` — CSS custom properties, base rules, panel
  scaffolding, list rows, state labels, physical projected-stage typography.
- `live-psalm/tailwind.config.js` — semantic colour mapping, radius scale,
  state-only colour tokens, shadows.
- Original UI primitives in `live-psalm/src/components/ui/`: `button`, `input`,
  `textarea`, `label`, `field`, `select`, `dialog`, `sheet`, `tabs`,
  `dropdown-menu`, `popover`, `switch`, `slider`, `badge`, `separator`, `kbd`,
  `primitives`.

### Application shell and modules

- `live-psalm/src/App.tsx` — saved shell, overlays, global shortcuts, modals
  and the presentation-editor overlay switch.
- `live-psalm/src/components/Header.tsx` — identity, status, command field,
  Outputs and More menus.
- `live-psalm/src/components/LibraryTabs.tsx` — six tab library, search,
  songs, Scripture browser, presentations, ticker, media and themes.
- `live-psalm/src/components/CenterWorkspace.tsx` — Preview/Program/Broadcast
  monitors, operator toolbar, drawers, section bar, slide grid/list/reflow.
- `live-psalm/src/components/PlaylistPanel.tsx` — Service panel, rows,
  section headings, Add and More menus, footer hints.
- `live-psalm/src/components/BottomControlBar.tsx` — stream, transition,
  timer and screen-override footer.
- `live-psalm/src/components/BibleBrowser.tsx` — browse model for books,
  chapters and verses.
- `live-psalm/src/scene/SceneEditor.tsx` and `ScenePanel.tsx` — Edit scene
  dialog and Scenes drawer.
- `live-psalm/src/presentation/PresentationEditor.tsx`,
  `EditorToolbar.tsx`, `SlideNavigator.tsx`, `PresentationInspector.tsx` —
  full-screen Presentation Editor.
- `live-psalm/src/components/SettingsModal.tsx` — settings modal and all tabs.
- `live-psalm/src/components/StreamingModal.tsx` — Broadcast & Streaming
  Setup dialog.
- `live-psalm/src/components/GlobalSearchModal.tsx` — global search dialog.
- `live-psalm/electron/main.cjs` — native window dimensions and title.

### Assets and typography

- `live-psalm/public/logo.png` — original 512×512 plaques artwork used by the
  header at 24×24.
- `live-psalm/public/icon.png` — original application icon.
- `live-psalm/index.html` — Inter 400/500/600 loaded from Google Fonts. The
  original interface's body family is Inter; the host did not previously have
  Inter installed or bundled in this workspace.
- `live-psalm/src/services/storage.ts` — default projection-theme presets used
  by the Themes tab (their image URLs are remote in the original).

## 2. Original shell and window (the reference)

The original application is a **single studio-first workspace**, not a sidebar
module application.

- Native window: title `Live Psalms`, initial size **1400×900**, minimum
  **1024×700**, Electron menu auto-hidden and removed, background `#0e0e10`.
- **Header — 48px**, `bg-card`, bottom border, horizontal padding 12px:
  - original logo at 24×24 and the title `Live Psalms`;
  - saved state, service title and screen count;
  - centred command/search field;
  - `Outputs` menu and `More` menu.
- **Left library panel — 300px**, `bg-card`, right hairline border:
  - six underlined tabs in one row: **Songs, Bible, Slides, Ticker, Media,
    Themes**;
  - each tab has its own original search, list or browser arrangement.
- **Centre workspace — flexible**, background `bg-background`:
  - top row with three side-by-side 16:9 monitors: **Preview, Program,
    Broadcast**;
  - operator toolbar with **Scenes, Backgrounds, Stage message, Pager, Pads**,
    an Auto-advance control, grid/list/reflow switch and `Slide settings`;
  - conditional drawers and a section jump bar;
  - the active item title/meta row and a slide grid, outline list or reflow
    editor.
- **Right Service panel — 292px**, `bg-card`, left hairline border:
  - panel header `Service`, item count, `Add` dropdown and More menu;
  - numbered service rows, section heading rows and expandable slide lists;
  - fixed footer hint.
- **Bottom production bar — 56px**, `bg-card`, top border:
  - left: `Start stream` and stream telemetry chip;
  - centre: transition selector;
  - right: countdown/timer controls and the `Screen` overrides
    (**Black, Clear, Logo, Freeze**).
- **Presentation Editor — full-screen overlay** with its own 48px toolbar,
  216px slide navigator, flexible canvas and 304px inspector.
- **Scene Editor — modal** `h-[min(92vh,52rem)] max-w-[76rem]` with source
  creation row, 208px Layers, flexible stage and 256px Properties.
- **Settings — modal** `max-w-[840px]`, 180px left navigation and seven tabs:
  Church profile; Display and transitions; Input & Output; Bible and library;
  OBS and network; Hotkeys; System and backup.
- **Streaming — modal** `h-[min(88vh,42rem)] max-w-3xl`.
- **Search — modal** `h-[min(88vh,32rem)] max-w-2xl`.

There is **no Dashboard page** in the original screen hierarchy. Searching the
original source for `Dashboard` only finds unrelated prose (`stream key help`).
Likewise there is no permanent module sidebar and no always-visible application
menu bar: Electron auto-hides and removes the menu; application actions live in
the header menus and in-context controls.

## 3. Original visual language

### Colour tokens

The original palette is neutral graphite. Blue/purple/navy tints were not used
for surfaces, selection or emphasis. Colour is reserved for state: live red,
preview steel blue, success green and warning amber, plus destructive red.

| Token | Dark | Light |
| --- | --- | --- |
| background | `#0e0e10` | `#f8f8f6` |
| foreground | `#e4e4e7` | `#1c1c21` |
| card | `#151517` | `#ffffff` |
| popover | `#18181b` | `#ffffff` |
| primary | `#efeff1` | `#212127` |
| primary-foreground | `#131316` | `#ffffff` |
| secondary | `#202022` | `#f1f0ee` |
| secondary-foreground | `#dfdfe2` | `#2a2a32` |
| muted | `#1f1f21` | `#f2f1f0` |
| muted-foreground | `#8f8f99` | `#666670` |
| accent | `#27272a` | `#edebe9` |
| destructive | `#be2d2d` | `#ba2c2c` |
| live | `#d53434` | `#be2d2d` |
| preview | `#628abc` | `#3b669b` |
| success | `#4a9673` | `#317254` |
| warning | `#cf9530` | `#a5651d` |
| border | `#27272a` | `#dfdfe2` |
| input | `#2c2c30` | `#d4d4d9` |
| ring | `#6f6f7b` | `#858593` |

Original radii follow `--radius: 0.375rem`: small surfaces and menu rows use
2px, controls use 4px, dialogs/monitors use 6px. Disabled controls use 45%
opacity. Hairline borders are 1px. Original shadows are reserved for floating
layers; there are no gradients, glows, blurs or neon effects.

### Typography and density

- Panel titles: 12px medium.
- Row title/body: 12–13px; body copy uses Inter.
- Secondary metadata: 11px muted.
- Field labels: 11px medium muted.
- Timers/counts: tabular/monospaced.
- Persistent state labels: 10px semibold uppercase, tracked (`0.08em`).
- No 9px text in the original design system.
- Icons are exceptional (chevrons, More, X, Check, Search); icon-only
  controls must have labels/tooltips. Line icons are 14–16px.
- Toolbars are 36–44px; panel headers are 44px; lists are flat with
  `border-t border-border/70`. Selected rows use `bg-accent`. Cards are not
  nested card-on-card; grouping uses borders and spacing.

### Components

- `Button`: variants default/secondary/outline/ghost/destructive/live; sizes
  xs (28px), sm (32px), default (36px), lg (40px), icon-sm (28px), icon-xs
  (24px); 4px radius; 45% disabled opacity.
- `Input`/`Textarea`: 32px compact inputs, 4px radius, 1px input border,
  transparent field over the surface.
- `Switch`: 32×18, primary fill when checked.
- `Badge`: 2px radius, 11px text, state-colour 15% fill and 40% border.
- `Tabs`: segmented and underline variants.
- `DropdownMenu`/`Popover`: popover surface, 4px radius, 1px border, 11px
  uppercase labels and 30px-ish rows.

## 4. Current implementation before this correction

The Phase 2 implementation was a complete new product shell. It had a
left module sidebar, a top bar, 16 independently navigable module pages and a
status bar. The following significant deviations were identified.

### Shell and navigation

| Area | Original | Current Phase 2 | Required correction |
| --- | --- | --- | --- |
| Main hierarchy | Header + 300px library + flexible studio + 292px service + 56px footer | Sidebar + top bar + module page + status bar | Replace with the original studio shell |
| Navigation | In-context tabs and menus; no sidebar | 16-item sidebar module navigation | Remove sidebar/module navigation; restore tabs and menus |
| Menu bar | Hidden/removed in Electron | Native Slint `MenuBar` with File/Edit/View/Production/Help | Remove menu bar; use in-app header menus |
| Dashboard | Does not exist | A Dashboard module with stat cards and quick actions | Remove Dashboard page; move useful core status honestly into studio/library/settings |
| Window | `Live Psalms`, 1400×900, min 1024×700 | `Live Psalm 2.0`, 1440×900, min 1180×720 | Restore title and dimensions |
| Branding | Original `logo.png`, `Live Psalms` | Custom generated brand mark and `Live Psalm 2.0` title | Use original asset and title |
| Panel widgets | None in original shell | Custom panel resize handles | Remove invented shell resizers |

### Visual language

| Area | Original | Current Phase 2 | Required correction |
| --- | --- | --- | --- |
| Surfaces | Flat panels, hairline dividers, no nested cards | Rounded card grids inside page cards and sidebars | Flatten into panels/lists with 1px borders |
| Accent | Light-ink interactive emphasis, state-only colour | Blue accent and blue-tinted status surfaces widely used | Restore neutral emphasis and state-only colour |
| Radii | 2px/4px/6px scale | 6–12px radii on many surfaces and cards | Restore original radius scale |
| Tokens | Original HSL RGB values above | Custom `#111214` etc. tokens | Replace with exact original token values and centralised Slint tokens |
| Typography | Inter 400/500/600, 11/12/13/16px roles, no 9px | System font; 9–10px labels common | Bundle Inter (OFL) and restore type roles |
| Icons | Lucide line icons, 14–16px, exceptional | Generated 72-icon set, often 10–12px, used decoratively | Use equivalent line icons at original sizes and only where meaningful |
| Components | Original button/input/tab/select/badge/switch primitives | Custom ActionButton/FillButton and custom status pills | Restore original component geometry, variants and states |

### Studio

| Area | Original | Current Phase 2 | Required correction |
| --- | --- | --- | --- |
| Monitors | Side-by-side 16:9 Preview, Program, Broadcast monitors | Single small stage in a module page | Restore three-monitor row with original state labels and controls |
| Program | Clear state with `Nothing is being projected`; live state red | Not represented with original studio presence | Restore Program monitor including clear state |
| Broadcast | Idle scene monitor, Setup action | Playback controls in a separate Streaming page | Restore Broadcast monitor and in-context setup |
| Monitor actions | Multiview, Slides/Scenes switch, Take live/Send to broadcast | Different playback buttons | Restore controls; clearly mark engine-unavailable actions |
| Operator toolbar | Scenes/Backgrounds/Stage message/Pager/Pads, Auto-advance, Slides/List/Reflow, Slide settings | Separate pages and toolbars | Restore toolbar and active drawers |
| Slide grid | Responsive numbered 16:9 tiles, Preview badge, section labels | Presentation card/list page | Restore grid with original tile overlays and selection styling |
| List view | Bordered outline rows, indexes, section labels, Take live | Different list | Restore outline list |
| Reflow | Inline text reflow | Different editor page | Restore an inline reflow surface |
| Section bar | Conditional section jump bar | Not present | Support when section metadata exists (preview data may not expose it yet) |

### Library

| Area | Original | Current Phase 2 | Required correction |
| --- | --- | --- | --- |
| Tabs | Six underlined tabs in one 300px panel | Six independent module pages | Restore panel with tabs |
| Songs | Search + New song + flat rows with title and artist/section meta | Module page with sidebar and detail pane | Compact original list |
| Bible | Search, primary/parallel version selectors, browse grid, whole-chapter/verses switch | Module page cards | Compact original browser |
| Slides | Search, New/Import buttons, 96×54 first-slide thumbnails, slide-deck list | Standalone module page | Compact deck list with open-editor action |
| Ticker | Destination card, search/new, quick ticker, saved tickers | Separate announcements page | Restore tab shell; unavailable ticker routing must be explicit |
| Media | Backgrounds/Media modes, categories, apply-to scope, thumbnail shelf | Media module with shelves and inspector | Restore compact media tab |
| Themes | 2-column theme preview grid | Theme status cards elsewhere | Restore theme preview grid; mark projection-theme application unavailable |

### Service panel

| Area | Original | Current Phase 2 | Required correction |
| --- | --- | --- | --- |
| Panel | 292px Service panel, 44px header, Add + More menus | Full service module page | Restore panel |
| Rows | Numbered flat rows, section headings, counts/meta, chevron, row menu | Cards and different row anatomy | Restore flat rows and footer hints |
| Headers | Uppercase tracked section headings with a short vertical rule | Different cards | Restore section heading appearance |
| Add/More | Dropdowns for section/song/scripture/media/sermon/announcement/countdown, templates, clear/delete | Buttons elsewhere | Restore menus and unavailable state for unsupported core mutations |

### Footer

| Area | Original | Current Phase 2 | Required correction |
| --- | --- | --- | --- |
| Layout | Three-column, 56px production bar | Status bar only | Restore footer |
| Stream | Start stream live button + telemetry chip | Status text in status bar | Restore transport/telemetry controls with honest engine-unavailable feedback |
| Transition | Centred 104px select | Absent | Restore |
| Timer | Tabular countdown chip, options | Absent | Restore visual controls; engine timer unavailable |
| Screen | Black, Clear, Logo, Freeze | Absent | Restore with clear unavailable-state feedback |

### Presentation Editor

| Area | Original | Current Phase 2 | Required correction |
| --- | --- | --- | --- |
| Entry | Full-screen overlay replacing the shell | Module page | Restore overlay opened from deck list/Edit/Slide settings |
| Toolbar | 48px contextual toolbar with navigation, insert tools, align/group, delete, undo/redo, File menu, Preview/Take live | Different toolbar design and buttons | Restore toolbar density and structure |
| Navigator | 216px slide navigator with collapse rail | Custom slide card strip | Restore navigator proportions and thumbnails |
| Canvas | Flexible dark stage, zoom, checkerboard/background | Custom card canvas | Restore dark working surface and zoom/footer |
| Inspector | 304px right panel, Design/Layers tabs | Custom card inspector | Restore inspector arrangement |
| Footer | Slide index, canvas size, zoom, grid/snap | Different footer | Restore |

### Scene Editor

| Area | Original | Current Phase 2 | Required correction |
| --- | --- | --- | --- |
| Entry | Centred modal with header `Edit scene` | Full page | Restore modal shell |
| Source row | Text, Shape, Image, Camera, Display, Window, Video device, Audio in, Media, Scene, Browser, NDI, Presentation; Undo/Redo/Copy/Paste, Snap, Fit/zoom | Different toolbar | Restore complete source row; unavailable source creation is explicitly disabled |
| Body | 208px Layers, flexible checkerboard stage, 256px Properties | Custom resizable columns and media shelf | Restore original column widths and test-pattern stage |
| Footer | Hint text; Cancel/Save scene | Different footer | Restore; Save scene remains explicitly unavailable until persistence/engine work |

### Dialogs and settings

| Area | Original | Current Phase 2 | Required correction |
| --- | --- | --- | --- |
| Settings | Modal, max 840px, 180px navigation, seven tabs, original footer | Full Preferences page with cards | Restore modal and tab structure |
| Appearance | 3 cards: System/Light/Dark | Different cards | Restore layout; Light/Dark functional, System explicitly unavailable |
| Displays | Detect displays, display list, output mapping | Environment card | Restore labels/rows; unavailable detection shown honestly |
| IO/OBS/API/backup | Original section groups and field labels | Various cards | Restore section hierarchy; engine-backed edits unavailable with explanation |
| Hotkeys | Two-column description + Kbd list | Shortcut cards | Restore exact original shortcut list and Kbd styling |
| Streaming | 3xl modal with status strip, destination tabs, quality and look groups | Full page | Restore modal shell and controls |
| Search | 2xl command dialog with grouped results and footer Kbd hints | Header search affordance only / no matching dialog | Restore modal; filter core-backed song/media results, keep unsupported scopes explicit |
| Context menus | Radix menus/popovers with item labels, hints, shortcuts and destructive rows | Native menu bar and bespoke menus | Restore anchored popovers for header/Add/More and scene/slide menus |
| Drag and drop | Media dragged onto stage/slides; service reorder | Limited custom DnD | Preserve native Slint DnD where core supports it; unavailable drops must not pretend to succeed |

## 5. Corrections applied by this pass

This section originally records the correction plan. All items below were
implemented in the pass documented in
[`UI_FIDELITY_CORRECTIONS.md`](UI_FIDELITY_CORRECTIONS.md); the final build,
tests, screenshots and residual differences are recorded there and in
[`UI_VISUAL_COMPARISON.md`](UI_VISUAL_COMPARISON.md).

The implemented corrections are:

1. Replace the module shell with the original header/library/studio/service/
   footer layout, title, window sizes and original artwork.
2. Replace the design tokens with exact original dark/light values, the
   2/4/6px radius scale, Inter typography and original component variants.
3. Restore the left library panel with its six underline tabs and compact
   contents for songs, Bible, presentations, ticker, media and themes.
4. Restore the three-monitor centre workspace, operator toolbar, drawers,
   slide item header and grid/list/reflow surfaces.
5. Restore the Service panel and production footer.
6. Re-home existing functionality into the restored surfaces instead of keeping
   the invented module pages.
7. Restore Presentation Editor, Scene Editor, Settings, Streaming and Search
   as overlays/modals with the original dimensions and section hierarchy.
8. Preserve the Rust core and typed command/event architecture. Engine-backed
   features that remain unavailable in Phase 2 must remain visible with clear
   unavailable feedback; no control may report a success that did not happen.
9. Add before/after screenshots, a visual comparison report, updated tests and
   updated project status; do not start Phase 3.

## 6. Explicit non-goals and boundaries

- This is not a redesign and no new visual identity is being introduced.
- No Electron, Chromium/Tauri/WebView, HTML/CSS/JS, browser APIs or HTTP IPC
  bridge will be introduced. Slint loads native assets/fonts only; remote theme
  image URLs from the original storage presets will not be fetched.
- The UI continues to own presentation state only. Media engines, audio, OBS,
  WebSocket, NDI, timers and output windows remain in the Rust platform/core
  layers. Because those engines are not part of the Phase 2 migration, their
  restored controls show disabled states or explicit unavailable notices.
- Phase 3 (production engines, full engine-backed persistence and output
  windows) is explicitly out of scope for this correction and will not start
  automatically.

## 7. Audit conclusion

The Phase 2 UI was structurally and visually a different product from the
original Live Psalms interface. The most significant deviations were:

1. the invented sidebar/module navigation and Dashboard;
2. the missing three-monitor studio, Service panel and production footer;
3. a non-original palette, font, radii, card nesting and icon treatment;
4. screen layouts (library, studio, editors, settings, streaming, search)
   re-expressed as new page designs instead of the original layouts.

Those four categories are the focus of the correction pass. Any residual
deviation will be listed explicitly in
[`UI_FIDELITY_CORRECTIONS.md`](UI_FIDELITY_CORRECTIONS.md) rather than described
as complete fidelity.


## 8. Phase 3.5 UI re-audit

The Phase 3 core implemented rich presentation, song, Bible, service and
runtime state, but the active Slint shell had not been brought up to the same
standard. This section records the re-audit and the corrections made in the
Phase 3.5 pass. The original interface remains the visual reference; no new
visual identity was introduced.

### 8.1 Findings, ranked by effect

| Area | Finding at the start of Phase 3.5 | Correction in Phase 3.5 |
| --- | --- | --- |
| Slide Settings | The centre toolbar control labelled **Slide settings** opened the Presentation Editor. Per-slide documents and the global/Bible/song style sheet were conflated. | The button now opens a dedicated right-hand **Slide settings** sheet. The sheet edits `SlideSettingsScope` (All/Bible/Songs), font, size, colours, case, bold, shadow, alignment, bands, line-height and letter-spacing, and resets scopes. It never opens or modifies presentation document structure. |
| Theme library | The Themes tab showed five invented cards and emitted a Phase 2 warning. | The tab lists the real stored themes, highlights the active base theme, and applies it through `SetActiveTheme`. All scopes retain their separate overrides. |
| Song library | Search and selection only; New song, Edit, Delete, Add and Go live were absent or warnings. | Search, New song, row selection, double-click add, per-row Add, Edit/Delete, Add to service and Go live are wired to authoritative content commands. |
| Song editor | No editor UI existed. | New modal with Title, Artist, Author, Language, Key, Categories, Copyright and raw lyrics. Section shortcuts append original-style headings; a text-file loader reads a lyrics file through the path dialog. Save to library, Save & add and Save & go live use the original three destinations. The `song-text` loader is the native equivalent of the original editor's file input. |
| Bible panel | Search, translation import, parallel translation and the whole-chapter switch were disabled, and the panel had no add/go-live actions. | Keyword search is live; book/chapter/verse and verse-range selection are connected; whole-chapter is authoritative; primary and parallel translations, import/export and Preview/Add/Go live are exposed. |
| Service panel | Add and More menu items were notices; context-menu actions were disabled; the service title was hardcoded. | All Add types are connected, template loading links real library sources, item preview/duplicate/move/remove/edit are wired, and the manager header/field values come from the selected service. A dedicated Service Manager modal edits title/date/notes, lists services and loads templates. |
| Presentation library | Search, New, Import, Add to service, duplicate and delete were absent or disabled. | Search uses the content read model; New creates a document; Add, Edit, Duplicate, Export, Delete and Import are wired. |
| Preview/Program monitors | Program and Broadcast were static placeholders. The centre previews used a legacy single-block projection. | Preview and Program monitor frames are rendered by the native renderer from the authoritative runtime snapshots and cached by content fingerprint. Program black, clear, restore and the toolbar Take live command are connected. |
| Header | The identity status said "Session preview" and the service title was hardcoded. | The identity shows the saved state; the subtitle uses the selected service title and display count. |
| Production bar | Black/Clear/Logo/Freeze emitted Phase 2 notices; the timer was a placeholder. | Black, Clear and Restore use the real Program commands and reflect active state. A real local countdown timer (1/5/10 minute, pause/resume, reset) is implemented. Streaming remains explicitly disabled as a later-phase transport. |
| Presentation editor | Speaker notes and auto-advance were not editable; layout and zoom controls emitted warnings. | Speaker notes and auto-advance fields are in the inspector. Unsupported layout/zoom controls are disabled rather than producing fake success. |
| Dialog architecture | The shell had no consistent modal set for new Phase 3 workflows. | Added native Slint `SlideSettingsSheet`, `SongEditorDialog`, `ServiceManagerDialog`, `ServiceItemEditorDialog`, `SermonOutlineDialog`, `FileTransferDialog` and `ConfirmDialog` components, all sized and styled with the restored tokens. |
| Accessibility | New controls needed stable labels and enabled-state semantics for the UI test backend. | New buttons and rows use existing `LsButton`/accessible-role patterns. UI tests verify the song editor opens and Slide Settings does not open the editor. |
| Out-of-scope engine controls | Media import/management, ticker output, settings pages for audio/OBS/NDI/backup/streaming, scene/source creation and multiview remain represented with unavailable states. | These are explicitly out of the Phase 3.5 production path. Target-area placeholders (Slide Settings, song/Bible/service workflows, Program controls) were replaced with real actions; controls that would imply Phase 4 engines are disabled or labelled unavailable rather than reporting false success. |

### 8.2 Alignment and component consistency

- The new dialogs use the same 1 px border, 6 px radius, 13/11 px type
  hierarchy, 20 px horizontal padding, header/footer divider and bottom action
  row as the restored Settings/Search modals.
- The Slide Settings sheet is anchored to the right edge and uses the original
  sheet interaction model, rather than being a centred generic dialog.
- The Service Manager uses a two-column layout (service/template library left,
  details right) and keeps the existing Service panel as the persistent
  run-sheet. Template loading is clearly described as replacing the selected
  service's items.
- Song, Bible and Service form controls use consistent 16 px labels, 28–32 px
  fields and 8–10 px vertical spacing. The new panels avoid card-in-card
  decoration and keep the original compact density.
- Preview/Program monitor images now preserve the real 16:9 rendered design,
  including backgrounds, multi-element bands, images and typography. The
  fallback single-block canvas remains only for environments where a frame
  cannot be produced.

### 8.3 Remaining UI limitations

These remain deliberately labelled and are not claimed as complete fidelity:

1. The slide-settings sheet does not duplicate the Presentation Editor's
   per-object inspector. Per-slide object content, geometry, backgrounds and
   notes remain in the Presentation Editor; Slide Settings is the scoped style
   sheet. This is an explicit separation to avoid the original naming
   confusion. The original sheet's embedded slide text/background fields are
   therefore not all present in the style sheet.
2. Slide layout presets, canvas zoom/grid/snap controls and shape objects are
   not implemented in the current document model/editor.
3. Media, ticker, broadcast/OBS/NDI/streaming, audio devices, scene source
   creation/multiview and the advanced Settings tabs remain later-phase
   engine work. Their controls are disabled or clearly marked unavailable.
4. The multi-display assignment UI is still the header Outputs menu and
   automatic primary/secondary assignment on discrete role toggles. A full
   per-display resolution/aspect chooser is not exposed in the shell.
5. Song Editor's live slide preview is not shown inside the modal; the saved
   song's generated slides are available in Preview/Program immediately after
   save. The lyric editor and section shortcuts update live.
6. Screen-reader labels are provided for the new accessible controls, but a
   full focus-order audit with a screen reader was not available.

See [`UI_FIDELITY_CORRECTIONS.md`](UI_FIDELITY_CORRECTIONS.md) for the concrete
file-by-file correction record and verification.
