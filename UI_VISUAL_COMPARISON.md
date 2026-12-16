# Live Psalm 2.0 — Visual Comparison Report

**Reference:** original Live Psalms repository at commit `ed036af`  
**Reference implementation:** Rust + Slint 1.19.1 desktop UI  
**Captured window:** 1400 × 900, Linux x86_64, Slint `winit-software` renderer under Xvfb  
**Date:** 2026-12-14 (captures completed 2026-12-15)  
**Related documents:** [UI_FIDELITY_AUDIT.md](UI_FIDELITY_AUDIT.md) ·
[UI_FIDELITY_CORRECTIONS.md](UI_FIDELITY_CORRECTIONS.md) ·
[PROJECT_STATUS.md](PROJECT_STATUS.md)

## 1. Evidence and method

The original Electron application is present in `live-psalm/` at commit
`ed036af`, but its dependencies are not installed and no original UI
screenshots were checked in. It was therefore not executed for a live
side-by-side capture. The comparison uses:

- original JSX/TSX markup and component hierarchy;
- original CSS custom properties and Tailwind token mapping;
- `docs/design-system.md`;
- original SVG/image assets;
- the original Electron window configuration;
- captured "before" images from the Phase 2 custom UI that this correction
  replaced.

The "before" screenshots are therefore the **Phase 2 custom UI baseline**, not
screenshots of the original Electron product. Pixel-level equality with the
original app is not claimed because no original render was available. The
post-correction screenshots are the native Rust/Slint application at the
original window size, exercising the same shell, library tabs, monitors,
editors and overlays.

Screenshots are in `docs/fidelity/screenshots/`. Pointer hover and tooltip
state were moved away before tab captures.

> **Capture-environment note:** under Xvfb with the Slint software renderer,
> some newly opened overlays were not present in the first grabbed frame until
> a subsequent pointer movement forced a repaint. The final overlay captures
> were taken after that refresh. This is recorded as a limitation of the
> headless software-rendering capture, not as visual fidelity evidence.

### Representative comparison

The two images below are the Phase 2 custom-UI baseline and the restored native
shell, both at 1400 × 900. The full after set (tabs, editors, dialogs, light
theme) is in section 3.

**Before — Phase 2 custom shell**

![Before: Phase 2 dashboard](docs/fidelity/screenshots/before-phase2-dashboard.png)

**After — restored Live Psalms shell in Rust/Slint**

![After: restored studio shell](docs/fidelity/screenshots/after-studio-songs.png)

## 2. Reference dimensions and tokens verified in source

| Property | Original reference | Restored implementation |
| --- | --- | --- |
| Window title | Live Psalms | `Live Psalms` |
| Default window | 1400 × 900 | 1400 × 900 |
| Minimum window | 1024 × 700 | 1024 × 700 |
| Header | 48 px | 48 px |
| Left library | 300 px, six tabs | 300 px, Songs/Bible/Slides/Ticker/Media/Themes |
| Centre monitors | Preview + Program + Broadcast | three equal sections with the same labels |
| Service panel | 292 px | 292 px |
| Production bar | 56 px | 56 px |
| Presentation Editor | toolbar + 216 px navigator + inspector 304 px + 28 px footer | same structure and measures |
| Scene Editor modal | `min(92vh, 52rem)` / `max-w-[76rem]`, 208 px layers, 256 px properties | same modal envelope and column measures |
| Settings modal | max width 840 px, 180 px nav, seven tabs | same |
| Streaming modal | `min(88vh, 42rem)` / `max-w-3xl` | 768 px wide, same section order |
| Global Search | `min(88vh, 32rem)` / `max-w-2xl` | 672 px wide, 512 px max height |
| Dark background / foreground | `#0e0e10` / `#e4e4e7` | exact tokens in `theme.slint` |
| Accent / live / preview / success / warning | `#27272a` / `#d53434` / `#628abc` / `#4a9673` / `#cf9530` | exact tokens in `theme.slint` |
| Radius scale | 2 / 4 / 6 px | exact tokens in `theme.slint` |
| Typeface | Inter 400/500/600 | bundled Inter variable font |

The full colour tables are in
[UI_FIDELITY_AUDIT.md](UI_FIDELITY_AUDIT.md#3-original-visual-language).

## 3. Screenshot inventory

### Before (Phase 2 custom UI)

- [`before-phase2-dashboard.png`](docs/fidelity/screenshots/before-phase2-dashboard.png)
  — invented module sidebar and Dashboard home.
- [`before-phase2-live-studio.png`](docs/fidelity/screenshots/before-phase2-live-studio.png)
  — Phase 2 "Live Studio" page, not the original shell.

### After (restored native Slint UI)

| Surface | Screenshot | What it demonstrates |
| --- | --- | --- |
| Shell / studio / Songs | [`after-studio-songs.png`](docs/fidelity/screenshots/after-studio-songs.png) | 48 px header, 300 px library, three monitors, service, production bar, original palette |
| Bible library | [`after-library-bible.png`](docs/fidelity/screenshots/after-library-bible.png) | original tab and compact Bible controls |
| Slides/Presentations | [`after-library-slides.png`](docs/fidelity/screenshots/after-library-slides.png) | original presentation list, search and New/Import row |
| Ticker | [`after-library-ticker.png`](docs/fidelity/screenshots/after-library-ticker.png) | four ticker targets, saved-ticker search and original Quick ticker arrangement |
| Media | [`after-library-media.png`](docs/fidelity/screenshots/after-library-media.png) | filter tabs, search, media grid; engine-backed background application unavailable |
| Themes | [`after-library-themes.png`](docs/fidelity/screenshots/after-library-themes.png) | five preset cards and illustrative theme previews |
| Presentation Editor | [`after-presentation-editor.png`](docs/fidelity/screenshots/after-presentation-editor.png) | full-screen editor, navigator, canvas, inspector, footer, File menu trigger |
| Scene Editor | [`after-scene-editor.png`](docs/fidelity/screenshots/after-scene-editor.png) | modal envelope, source/action row, layers, stage, properties, Cancel/Save footer |
| Settings — profile | [`after-settings-profile.png`](docs/fidelity/screenshots/after-settings-profile.png) | 840 px dialog, seven tabs, profile fields |
| Settings — display | [`after-settings-display.png`](docs/fidelity/screenshots/after-settings-display.png) | Light/Dark theme cards and output mapping controls |
| Streaming setup | [`after-streaming.png`](docs/fidelity/screenshots/after-streaming.png) | status strip, Recording, Destination, Quality, Look and footer |
| Global Search | [`after-search.png`](docs/fidelity/screenshots/after-search.png) | grouped native results, keyboard hints, reference-style input |
| Light theme (optional) | [`after-light-theme.png`](docs/fidelity/screenshots/after-light-theme.png) | same shell rendered with the restored light tokens |

## 4. What visually changed

### Shell and navigation

The Phase 2 interface used an invented vertical sidebar and Dashboard module
pages. The restored UI removes that structure from the active application and
uses the original header → library → three-monitor studio → Service panel →
production bar composition. The header now carries the Live Psalms logo and
service identity; the centre exposes Preview, Program and Broadcast; the
Service grid and numbered rows use the original visual grammar.

### Colour, type and density

The Phase 2 purple/green surface system and generic material were replaced with
the exact original dark/light tokens, Inter, 2/4/6 px corners, compact controls,
45% disabled opacity, original button variants and floating-panel treatment.
The main shell and all restored overlays use the same central token file.

### Library

All six original tabs are present as underline tabs. Songs exposes the compact
search/New song/row list; Bible exposes search/import, translation selectors,
the Whole chapter/Verses switch, books and reference; Slides exposes the
presentation browser; Ticker now shows all four target controls instead of
clipping two of them; Media keeps its filter row and tile grid; Themes shows the
five preset cards. Filtering and selection that have core commands are wired
back through the Rust command boundary.

### Editors and overlays

The Presentation Editor matches the original full-screen proportions and
control groups. The Scene Editor is once again a modal with the 52rem/76rem
envelope, source row, 208/256 px side columns and detached footer. Settings,
Broadcast & Streaming Setup and Global Search use their original modal widths
and section ordering. Several engine-backed sections remain disabled or preview
states; that is explicit in the screens and in the limitation list below.

## 5. Deviation-by-deviation result

| Original destination | Phase 2 deviation | Correction result |
| --- | --- | --- |
| Live Psalms shell | Sidebar and Dashboard module | Restored header/library/studio/service/footer; no sidebar or Dashboard in active UI |
| Original dark palette | Purple/green custom palette | Exact original token values |
| Inter + compact type | Generic font and card-heavy density | Bundled Inter, original button/row/density conventions; some dense editor captions still 9–10 px |
| Three-monitor studio | Module "Live Studio" page | Three equal Preview/Program/Broadcast sections with operator row and slide views |
| Six-tab library | Sidebar pages | Six restored underline tabs with original tab order |
| Presentation Editor | Separate module page | Full-screen native editor with 216 px navigator, 304 px inspector and 28 px footer |
| Scene Editor | Phase 2 modal/editor controls | Original modal envelope and three-column scene layout; internals retain some Phase 2 controls |
| Settings | Module page | 840 px, 180 px nav, seven-tab modal with functional Light/Dark theme |
| Streaming setup | Module page | 768 px modal with original section order |
| Global Search | Missing/placeholder | 672 px command dialog, songs/media filtering, keyboard hints; scope narrower than original |
| Service panel and production bar | Missing | Restored 292 px Service panel and 56 px production bar |

## 6. Residual differences after this pass

The following are visible differences or functional gaps and are deliberately
not hidden in the comparison:

1. **No original-app screenshot baseline.** The original Electron app could not
   be installed/run here and no original screenshots were in the repository.
   The "before" images are the Phase 2 redesign. The original reference used in
   this pass is source/CSS/asset-derived.
2. **Engine-backed controls remain disabled/preview.** Broadcast, recording,
   output routing, audio, OBS/NDI/WebSocket, timers and display engines are not
   implemented in Phase 2. Their screens show the original layout but report
   unavailable states instead of faking engine success.
3. **Global Search is narrower and is not autofocused.** Only songs and media
   are indexed. The dialog keeps the original scope wording/reference
   placeholder, while actual results are limited; the user must click the field
   before typing (programmatic focus on this conditional overlay suppresses its
   first paint with the current Slint software renderer).
4. **Presentation Editor inspector actions are partial.** The layout,
   navigation and slide rendering are native and restored; various editing,
   insert, persistence and history actions are disabled or report preview
   limitations.
5. **Scene Editor internals still carry Phase 2 styling.** The modal geometry,
   layer/stage/property divisions and footer are restored, but the dense
   internal property controls and some 9–10 px captions are not a line-for-line
   React port.
6. **Service rows do not yet switch the centre presentation.** The welcome
   starter selection is aligned; arbitrary service-item linkage remains Phase 3
   work.
7. **Ticker, themes and media previews are schematic.** Remote/asset/theme-pack
   application and real media rendering are not connected.
8. **Settings beyond theme are preview-only** or disabled, and the System
   theme option remains disabled.
9. **Windows visual/build verification was not performed** in this Linux
   environment.
10. **Headless capture requirement.** Some overlays needed a pointer movement
    to refresh under the Xvfb software renderer before their screenshot. The
    app's state was confirmed immediately by the Rust/Slint UI tests and by
    subsequent interaction.

## 7. Conclusion

The Phase 2 sidebar/Dashboard product was replaced, in the active UI, by the
original Live Psalms shell and its hierarchy. The original visual identity,
colour system, font, panel measures, library tabs, three-monitor studio,
Service panel, production bar, editors and dialog envelopes are restored in
native Rust/Slint. The main visual deviations from the audit—invented
navigation, missing studio, wrong tokens and re-expressed screens—are resolved.
Residual differences are tracked above and in
[UI_FIDELITY_CORRECTIONS.md](UI_FIDELITY_CORRECTIONS.md); Phase 3 has not been
started.
