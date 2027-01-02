# Phase 8 — Themes and Slide Settings parity

## Theme library

- The native catalogue matches the 18 built-in Electron presets in
  `DEFAULT_THEMES` (names, ids, fonts, weights, colours, alignment, transform,
  letter spacing, scrim, blur, shadow, lower-third flag and background media
  URLs).
- Legacy native theme ids (`theme-midnight`, `theme-paper`, etc.) are migrated
  onto the matching Electron preset on hydrate; custom themes and their
  per-theme overrides are preserved.
- Applying a theme selects that theme's defaults and its own Bible/song slide
  settings. Customisations on other themes remain untouched.
- The Themes tab uses Electron's two-column card layout: aspect-ratio-style
  background preview with scrim, `Aa` in the theme font/weight/italic/colour
  and alignment, name row, active check mark and accent dot.

## Slide Settings scope relationship

- `All` (`global`) edits mutate the active `Theme` itself.
- `Bible` and `Songs` edits are stored per theme as partial overrides in
  `SlideSettings::theme_overrides[themeId]`, never in the theme library and
  never shared across themes.
- Human scope labels and defaults match Electron (`All` / `Bible` / `Songs`).
  The native build retains its previously fixed Bible main default of 108 px
  and song default of 100 px.
- Reset clears only the active theme's Bible or Songs override. Switching
  themes restores each theme's defaults/overrides independently.
- Generated Bible, song and presentation slides are restyled when styles
  change, including live Preview/Programme snapshots and safe-area bounds.
- Legacy global Bible/song overrides are migrated onto the active theme.

## Slide settings sheet

The native sheet matches Electron's `InspectorPanel` sections and copy:

1. Scope selector, Reset button, scope description.
2. Live preview with preview-only safe-area guide.
3. Content: read-only scripture notice or main text, top line, bottom line.
4. Sections: close-to-main vs screen-edge placement skeleton cards, top/main/
   bottom size controls, top/bottom visibility switches, main vertical align.
5. Safe area: left/right/top/bottom percentage fields (0–45), reset margins,
   show safe-area guide toggle.
6. Lyric motion: 23 effects, 21 mood presets, duration 100–10000 ms, reveal
   direction, after-motion Still/Grow/Shrink/Up/Down, amount Subtle/Standard/
   Dramatic, Carousel around-opacity, adaptive dense-text shortening, Replay.
7. Type: font family (built-in + uploaded), upload control, weight, case,
   line height, alignment, bold/italic switches, text and accent colours.
8. Background: media-library background selector (Theme default/No background,
   images, motion loops), dark overlay, background blur.
9. Speaker notes (active item notes, synced to the presentation slides used by
   the stage display).

Background images/video layers use the theme/media-library selection rather
than the older hard-coded Unsplash preset dropdown. Offline/missing image URLs
fall back to the theme's designed gradient. Background blur is rendered with
a separable blur pass and the dark overlay is applied exactly from the theme's
`scrimOpacity`.

## Lyric motion runtime

- `content::lyric_motion` now includes the shared plan/evaluation model
  (grapheme/word/line grouping, stagger order, effect equations, adaptive
  duration, after-motion drift and Carousel spring).
- `render::render_slide_with_motion` applies the evaluated entrance to the main
  lyric/scripture text, including opacity, displacement, scale, rotation,
  blur, letter-spacing, clip reveal and block drift. The static render path is
  unchanged and the final animation frame equals the static slide.
- The Slide settings preview replays motion and auto-restarts when the slide,
  theme style or motion timing changes. Studio Preview/Programme output frames
  also animate on slide change through the authoritative render worker.

## Verification

- `cargo test --offline -p content --lib`
- `cargo test --offline -p content --test theme_slide_settings_parity`
- `cargo test --offline -p render --lib`
- `cargo test --offline -p broadcast-native` (14 passed)
- `cargo test --offline -p app-commands -p app-state` (15 + 11 passed)
- `broadcast-native --check` (headless broadcast/core smoke, passed)
- Xvfb GUI checks for Themes and Slide Settings (scope, safe-area guide,
  sections, lyric motion controls/replay, type, background, notes).

## Reported issue fixes (2027-01-01)

- **Section placement:** grouped mode now clusters the visible top, main and
  bottom bands around the main text with 18 px gaps instead of pinning the
  bands to the safe-area edges. The main box shrinks toward its wrapped content
  height (capped at 68% of the safe area) and the whole stack follows
  `mainVerticalAlign` (`Top`/`Middle`/`Bottom`). Screen-edge mode keeps the
  main box filling between the edge bands.
- **Lyric motion stability:** fixed the separable background-blur row indexing
  for non-square layers and added regression coverage that renders every one
  of the 21 mood presets mid-entrance without panic.
- **Auto-fit Bible/song text:** generated Bible and song styles enable
  `auto_fit` (with wrapping) for main, top and bottom bands, and static plus
  lyric-motion renderers now share the same `fit_text_layout` scale search so
  long passages shrink to fit their slide bounds in both paths.
- **Preinstalled default Bible versions (supersedes the earlier 5-text set):**
  new workspaces preinstall all 14 translations from Electron's manifest
  (12 English + 2 Swahili), matching the Electron "Offline" list, with NKJV
  active by default. Existing workspaces receive any missing manifest texts
  once via `bundled_bible_seed_version` version 2. Licence metadata stays
  attached so restricted translations remain usable offline while their full
  text is omitted from exports/project packages. Legacy extra assets outside
  the manifest are no longer seeded.
- **Grouped section placement persistence:** generated song/Bible presentations
  now run through the shared safe-area/band-placement layout at creation time,
  not only after an edit, so setting Close to main before creating or
  launching content no longer drops slides back to the screen edges. Scoped
  overrides, safe margins and grouped bounds survive save/reload and theme
  switching (regression test added).
- **Network settings location:** the `Settings → NDI and network` tab embeds
  the full Network workspace panels (status, server, credentials, clients,
  audit, NDI runtime and capabilities) inside the Settings scroll, sharing the
  same panel implementation as the top-level Network workspace.

## Media library, backgrounds and transport parity (2027-01-01)

- **Media Vault and library tab:** native media assets are durable workspace
  records (`media_asset`) stored as local copies in the application data
  directory (`media/`, with extracted video thumbnails in `media/thumbs/`).
  The Media tab has Backgrounds/Media sub-modes, search, Upload with
  background/foreground shelf placement (`Backgrounds` vs `Videos`/`Images`),
  All/Videos/Images counts, clear background, Every slide/This item/Selected
  slide apply targets, applied badges, card actions (Apply as background,
  Set as Live Video BG, Preview, Present now, Add to service, Delete) and
  legacy referenced-media rows.
- **Background precedence and media layers:** effective backgrounds resolve
  slide → item → global → theme exactly like Electron `slideBackground.ts`,
  with explicit media kind or extension/`data:video` inference. Item
  backgrounds live on service items; the service-wide layer persists in
  workspace metadata and clears item/decorative slide layers while keeping
  textless foreground media slides. Deleting a vault asset clears layers that
  point at it. Missing/offline paths fall back to the theme gradient.
- **Rendering:** native slide rendering now draws item/global/slide/theme
  image and video backgrounds, uses decoded video frames from the shared
  MediaEngine frame store for live preview/programme/output, draws textless
  pure-media slides with contain/no scrim/no theme blur, and applies theme blur
  only to decorative media backgrounds.
- **Slide settings + Inspector background group:** the background selector
  lists vault images/motion loops plus references/legacy assets; active
  service backgrounds (Whole service, selected item) appear as clearable rows;
  the live preview uses the resolved media-layer context. The quick
  Backgrounds drawer applies vault assets to the chosen target scope or clears
  backgrounds.
- **MediaPlayerBar and live scene transport:** live textless video slides show
  the transport deck (Play/Pause, Restart, ±10 s, Stop & clear, seek timeline,
  elapsed/duration/remaining, Loop, 0.5–2× speed, end behavior
  clear/hold/loop/logo, mute + volume, Minimize/Expand, On air/Paused status).
  The Broadcast monitor overlays per-source Live Scene media controls for
  visible scene Media elements (±5 s, Play/Pause, restart, seek, speed, loop,
  duration). Logo end-behavior and the footer Logo control render the church
  identity standby screen; media transport uses real FFmpeg-driven MediaEngine
  playback with loop/speed/volume controls and pure-media audio routing.
- **Preview/Present workflow:** media preview shows still/video-preview tiles
  in the Preview monitor (double-click or Present sends it live as a textless
  media slide and adds it to the service), while Add to service creates the
  foreground slide without going live.

### Verification

- `cargo test -p content --test media_background_parity` (background
  precedence, pure-media blur exclusion, persistence, delete cleanup).
- `cargo test -p render --lib media_background_precedence` (image/video frame
  layers, slide precedence, pure-media no-scrim/no-blur).
- Xvfb GUI evidence under `docs/phase8-media-evidence/` (14 offline
  translations in picker with NKJV default, media library sub-modes/cards/menus,
  background apply/preview/present, MediaPlayerBar and end-clear hiding, grouped
  placement, Logo standby screen). Verified with the optimized release binary
  as well as the debug build; `target/release/broadcast-native --check` passed.
- Follow-up parity details: MediaPlayerBar is hidden when the Programme is
  black/clear/logo; the Logo standby screen renders the church name/tagline/logo
  even before the first slide goes live; the Backgrounds drawer/tab active
  state ignores theme-default media URLs so Clear background only reflects
  operator-applied slide/item/global layers; background hints wrap inside the
  narrow library panel.

## Follow-up operator UX parity fixes

- Slide Settings no longer renders the redundant Content / Top line / Bottom line section; speaker notes remain.
- Media tab no longer renders the legacy Referenced media strip.
- Bible search rows drop the decorative magnifier icon; segmented controls in Media and Bible use equal-width items.
- Shell status clutter was reduced: live/active badge overlays were removed from Programme, Service, Scene and Slide rows.
- Service item titles use a slightly smaller type scale.
- Text/Accent colours in Slide Settings use native swatch controls with an HSV colour-picker popover (hue bar, saturation/value area, presets) instead of hex text inputs.
- Font selection now loads system fonts, resolves uploaded fonts from their embedded family metadata, falls back to serif/sans families for offline Google-font names, and renders a synthetic italic shear when no italic face exists. Global type changes also restyle existing standard presentations.
- Select menus and row/popup menus render in a deferred overlay layer instead of pushing layout downward.
- Inline inputs support click-to-place caret, drag selection/highlighting and measured horizontal scrolling; multiline inputs scroll with the wheel and keep the cursor line in view.

## Second UX follow-up

- Font switching now resolves unavailable presets to installed serif/sans families and loads only the chosen face (preventing the system-font scan from ballooning memory/crashing). Uploaded font families still resolve from metadata, and synthetic italic remains available when no italic face exists.
- The Speaker notes section was removed from Slide Settings.
- Screen-edge band placement now sizes the top/bottom bands from their font sizes with an 8px gutter, leaving the main text box most of the safe area.
- Media card titles use the same reduced compact title scale as service rows.
- The colour picker now includes an editable hex input that updates the colour live and stays open while editing.

## Third UX follow-up

- Main text auto-fit now binary-searches the largest fitting size below the requested size, so dragging the Main size slider is monotonic instead of occasionally shrinking when increased.
- Slider tracks now compute values from the pointer position, emit only when the quantized value changes, and avoid duplicate command floods while dragging (reducing resize lag).
- The quick Backgrounds drawer now shows only assets on the Backgrounds shelf, not foreground media clips/images.
