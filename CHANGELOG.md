# Changelog

Live Psalms follows [Semantic Versioning](https://semver.org/):
`MAJOR.MINOR.PATCH`. The version in `package.json` (mirrored in `VERSION` and
the root of `package-lock.json`) is the single source of truth; release tags
are `v<version>` and must match that version.

## [1.5.29] - 2026-12-20

### Added — OBS-style combined microphone + programme audio mixer

- New default **Source: Microphone + programme audio** mixes the selected
  microphone/line channel with the active Broadcast Scene audio (media, NDI
  and scene audio-input elements) in one encoder destination.
- Added independent **Microphone gain / Mute microphone** and **Programme
  audio gain / Mute programme audio** controls. Changes apply live without
  recreating the encoder destination track or interrupting the stream.
- The audio meter, WebCodecs stream, native-engine stream, recording input and
  confidence monitor all use the same combined mix. Microphone recovery keeps
  programme audio flowing while the device is retried.
- Existing saved single-source settings migrate once to the combined mix
  (Silent remains Silent); the previous Microphone-only, Programme-only and
  Silent modes remain available.
- Added combined-mix tests for the encoder graph and confidence monitor; audio
  source precedence tests updated.

## [1.5.28] - 2026-12-20

### Fixed — selected Microphone / line audio was ignored

- When the active Broadcast Scene had any scene audio (NDI audio, media audio
  or a scene audio-input element), that scene track overrode the explicit
  **Input & Output → Audio input → Microphone / line** selection everywhere:
  the broadcast meter, the encoder input graph/stream and the confidence
  monitor. This made the selected USB microphone appear dead.
- Audio source selection is now authoritative everywhere:
  - **Microphone / line** always captures/meters/monitors the selected device,
    even when scene audio tracks exist.
  - **Programme audio** uses the scene mix when present (existing fallback).
  - **Silent** captures no audio even when the scene has audio.
- The live scene-audio subscription now switches an already-running encoder
  graph according to the same rules, and scene-stream changes no longer
  rebuild a microphone meter unnecessarily.
- Updated audio source-priority tests (321 total).

## [1.5.27] - 2026-12-19

### Fixed

- Fixed **Show Livestream on Audience** still not appearing. The v1.5.26
  program-feed overlay had been inserted inside the full-slide countdown JSX
  branch, so it only mounted while that countdown was active. The overlay is
  now rendered at the Audience root after the complete normal-mode tree, so
  it appears whenever the setting is active, independent of countdown state.

## [1.5.26] - 2026-12-19

### Fixed

- Restored **Show Livestream on Audience** on the Audience display. The
  independent Audience renderer remains the base picture; when the setting is
  enabled, the shared program feed overlays it (same `ProgramFeedView` raw IPC
  path the LED wall uses, now 30 fps / max 1920 px). Turning the setting off
  returns to the independent Audience picture.

## [1.5.25] - 2026-12-19

### Changed — restore independent Audience output

- Restored the Audience output to its own independent renderer (the
  pre-v1.5.17 `AudienceOutputWindow` rendering tree: background, camera,
  scrim, text/presentation foreground and audience ticker/alerts/countdown).
  It no longer uses the shared Program `SlideCanvas` component.
- Removed the Program-feed overlay/state (`audienceShowBroadcast`) from the
  Audience window. Audience now always renders its own picture like the LED
  wall, even if Show Livestream on Audience was previously enabled.
- Removed the now-unused `hideText` prop from the shared `SlideCanvas`.
- Raw NDI transport, Countdown text binding, pure-media blur handling, Scene
  Editor performance work and the LED/network program-feed infrastructure
  remain intact.

## [1.5.24] - 2026-12-19

### Changed / Fixed

- Updated the raw program feed for Electron output windows to **up to 30 fps
  and max 1920 px wide** (from 60 fps / 1280 px). The 60 fps readback/IPC path
  overloaded the control window's main thread and could make all displays lag
  while Show Livestream on Audience was active.
- The raw capture scratch canvas now uses `willReadFrequently: true` (CPU-backed
  readback) so per-frame `getImageData` does not stall the GPU canvas pipeline.
- Raw-only Electron output subscribers still avoid JPEG encode/decode; network
  HTTP MJPEG remains up to 30 fps.

## [1.5.23] - 2026-12-19

### Changed — smooth Show Livestream on Audience

- Electron output windows (Audience/LED and the Program feed) now receive the
  shared broadcast canvas over IPC as raw **RGBA** frames at up to 60 fps
  instead of the previous JPEG encode → IPC → decode round trip. Raw IPC
  frames are scaled to at most 1280 px wide; the browser/network `/api/program-feed`
  remains multipart JPEG at up to 30 fps.
- The feed demand is tracked per transport: raw only while Electron output
  windows subscribe, JPEG only while HTTP/network consumers are present. A
  raw-only Audience window no longer makes the control window JPEG-encode the
  whole composite, so browser and NDI scenes stay smooth while mirroring
  Program/Broadcast.
- ProgramFeedView accepts raw IPC frames directly into its canvas (with the
  legacy JPEG path kept as a fallback) and subscribes with the same shared
  program feed.

## [1.5.22] - 2026-12-19

### Changed

- Updated NDI settings/help text and README to reflect the v1.5.21 raw RGBA
  display path: JPEG quality no longer affects normal NDI display (legacy MJPEG
  clients/fallback only). Max width and frame-rate cap continue to apply.

## [1.5.21] - 2026-12-19

### Changed — OBS-like raw NDI display path

- NDI display frames now travel from the native receiver as raw **RGBA8**
  over a loopback binary HTTP stream (`/raw`) instead of being JPEG-encoded by
  WIC and JPEG-decoded again in Chromium. The renderer reads the binary frames
  and paints a shared offscreen canvas that SceneCanvas draws directly.
- The native receiver converts NDI frames straight to RGBA, downsizes to the
  configured max width and publishes them to raw clients; JPEG encode/resize
  only runs when a legacy MJPEG client is actually connected. The frame hub
  tracks JPEG and raw clients separately and keeps the newest pending frame
  per client (no queue buildup).
- This mirrors the key OBS/DistroAV approach for the Electron architecture:
  receive full-bandwidth NDI, hand decoded pixels to the compositor without an
  intermediate MJPEG round trip, and use source-rate pacing. The existing
  source-fps-aware pacing and continuous animation-frame repaint remain.

## [1.5.20] - 2026-12-19

### Fixed

- Fixed NDI sources getting stuck on their first frame after v1.5.19. A
  multipart-MJPEG `<img>` does not fire a DOM load event for every frame, so
  repaint cannot wait on frame-arrival events; the canvas again polls every
  animation frame. NDI canvases now use the configured receiver frame rate
  (e.g. 60 fps) instead of the browser element's generic 30 fps default.
  The native source-fps pacing and early skip of capped frames from v1.5.19
  remain in place.

## [1.5.19] - 2026-12-19

### Fixed

- Reduced NDI stutter/lag, especially when a source runs at or near the frame
  rate cap:
  - MJPEG/NDI frame arrival now marks SceneCanvas dirty and repaints on the
    next animation frame. MJPEG-only scenes no longer poll the canvas on a
    fixed timer that could skip or delay frames.
  - Native frame pacing now uses the source frame rate: matching-rate frames
    are never dropped because of wall-clock jitter; decimation of faster
    sources allows a small interval tolerance. Frames skipped by the cap now
    bypass RGB conversion, resize and JPEG encoding entirely.
  - Audio capture is skipped at the SDK call when NDI audio is disabled.

## [1.5.18] - 2026-12-19

### Added

- Scene editor text elements now have a **Countdown** binding
  (`countdown.text`). It renders the active countdown timer text (including
  `+` overtime formatting) in the editor preview, Preview/Broadcast scenes and
  scene multiview, updating as the countdown changes.

### Fixed

- NDI **Discover** no longer returns after the first source arrives: the
  native receiver now keeps the finder running for the full 3-second discovery
  window and reads the accumulated source list. Manual Discover bypasses the
  5-second source cache so newly activated NDI sources appear immediately.

## [1.5.17] - 2026-12-19

### Changed

- The Audience output now renders the same `SlideCanvas` component as the
  Program monitor, so its background, camera, scrim, main text and
  presentation-slide foreground match Program. Audience-only overlays
  (full-slide countdown, nursery alert, ticker, emergency/logo/fullscreen
  video) remain layered above; the explicit Livestream-on-Audience overlay is
  unchanged.

### Performance

- Reduced Scene Editor modal lag:
  - editor preview canvas is capped at 960x540 and 20 fps;
  - drag/rotate/crop pointer updates are coalesced to at most ~60 Hz;
  - `SceneCanvas` now skips idle repainting for static scenes (2 fps refresh
    only), while sources with cameras/media/browsers/nested scenes or active
    animations keep their configured cadence. React changes still paint
    immediately.

## [1.5.16] - 2026-12-19

### Reverted

- Reverted the v1.5.14 Broadcast SceneCanvas live-background fallback: a
  saved broadcast scene again renders its own canvas background and elements
  without the injected live slide/theme background video plumbing. The
  v1.5.15 pure-media blur exemption (decorative theme Background blur only;
  presented image/video foregrounds stay sharp on Preview, Program, Audience,
  LED wall and thumbnails) remains.

## [1.5.15] - 2026-12-19

### Fixed

- Theme **Background blur** now applies only to decorative backgrounds behind
  text. Pure image/video media slides (textless foreground media) stay sharp
  on Preview, Program, Audience, LED wall, the Broadcast SceneCanvas and slide
  thumbnails, regardless of the theme's blur level. Blurring a decorative
  background no longer requires setting the theme blur to 0.

## [1.5.14] - 2026-12-18

### Fixed

- Fixed presenting image/media slides on the Broadcast scene canvas: scenes
  without an explicit presentation element now draw the live slide's effective
  background (slide > item > global > theme) instead of masking it with the
  scene's static canvas background. The theme's Background blur, live opacity
  and scrim are applied; video backgrounds are played through a muted looped
  element. Presentation slides and nested scene renders are unchanged.

## [1.5.13] - 2026-12-18

### Removed

- Removed the WebGL2 GPU compositor and color-managed layer pipeline. Scene
  rendering is back on the Canvas2D `drawScene` path. Adaptive bitrate,
  resilient reconnect and the explicit scene/source activation graph remain.

## [1.5.12] - 2026-12-18

### Added

- Added a color-managed WebGL2 scene compositor for full-size broadcast/preview
  canvases. Video-like layers are uploaded as textures and transformed, masked,
  alpha-blended and encoded to sRGB in linear light; complex text/vector/slide
  layers use cached transparent textures. Canvas2D remains the automatic
  fallback and small multiview tiles stay on Canvas2D to conserve WebGL
  contexts. HDR output is intentionally deferred.
- Added closed-loop adaptive bitrate for WebCodecs streams. Transport queue
  pressure, latency, dropped packets and keyframe-recovery state can step the
  live encoder down; stable periods probe upward again, and the learned bitrate
  is preserved across reconnects.
- Reconnect now uses up to 20 jittered exponential-backoff attempts (1.7×,
  capped at 60 s) instead of five fixed attempts ending after ~31 seconds.
- Added an explicit scene/source activation graph. Hidden scene elements no
  longer acquire capture devices/browsers/NDI or contribute audio; nested
  visible scenes are walked with cycle/depth protection.

## [1.5.11] - 2026-12-18

### Fixed

- Made NDI settings effective: hardware acceleration now sends the NDI codec
  metadata request; framesync uses the NDI framesync API; NDI audio is routed
  into the broadcast audio mixer with source-timing/network scheduling; the
  3-second timeout also detects silent video stalls; alpha blending is applied
  in the native converter.
- Removed the inaccurate YUV Range and YUV Color Space controls (NDI runtime
  now handles the BGRX conversion).
- Added visibility-aware cleanup: paused receivers are reaped after two
  minutes without viewers, alongside existing quit/window-loss cleanup.
- Cached NDI discovery results for five seconds, coalesced concurrent
  lookups, and gave each receiver a unique name including its source name.

## [1.5.10] - 2026-12-18

### Added

- Added the remaining OBS-style NDI source settings: Framesync
  (experimental), Fix alpha blending, YUV Range, YUV Color Space, Latency
  Mode and Enable audio; Bandwidth now defaults to Highest.
- NDI settings apply immediately by reconfiguring active receivers instead of
  waiting for an app restart or reopening the source.
- Added a **Restore NDI defaults** button that resets only the NDI settings.

## [1.5.9] - 2026-12-18

### Added and restored

- Restored the phase 8 managed NDI receiver, recovery path and diagnostics
  integration after the temporary 1.5.8 rollback.
- Added NDI source settings to **Settings → OBS and network → NDI input**:
  Behavior (Pause / Keepalive / Reset), Timeout (Keep last frame / Clear
  after 3 sec), Bandwidth (Highest / Lowest / Audio Only), Audio/Video Sync
  (Network / Source Timing) and Request hardware acceleration. These are
  persisted and forwarded to the native receiver.

## [1.5.8] - 2026-12-18

### Reverted

- Temporarily reverted the phase 8 NDI receiver updates after lag and
  reconnect regressions. Superseded by 1.5.9, which restores them with
  configurable NDI source behavior.

## [1.5.7] - 2026-12-18

### Changed

- Removed the **Crop source** section from scene-element properties. Canvas
  Alt-drag cropping remains available.

## [1.5.6] - 2026-12-18

### Fixed

- Audience display no longer flickers when enabling **Show Livestream on
  Audience** or re-selecting the Audience output: an already-visible output is
  not bounced out of fullscreen, and the stream feed switches in place behind
  the first decoded frame instead of reloading the window.
- Slide transitions now animate only the slide text/content snapshot. The
  Program/Audience canvas and background remain static, and the mirrored
  broadcast Program view no longer transitions as a whole canvas.

## [1.5.5] - 2026-12-18

### Fixed

- The Settings Bible library shows available translations again (preloaded and
  imported). Removing a preloaded translation now hides it persistently from
  both the Settings list and the Bible-tab selectors; imported Bibles still
  delete properly and clear caches.
- When **Show Livestream on Audience** is enabled, the Program monitor now
  mirrors the shared broadcast canvas frame-for-frame, including scene
  animations, and follows broadcast ticker visibility.

## [1.5.4] - 2026-12-18

### Fixed

- Bible passages add and translations work again after deleting imported
  Bibles: self-heal the polluted custom-Bible list that shadowed preloaded
  NKJV/SUV datasets with empty books.
- Imported Bibles are now listed separately from preloaded translations, and
  removing an imported Bible clears its cache and selected-translation state.
- Saving any setting no longer fires a redundant church-profile update that
  rebuilt the media array and restarted broadcast scene media. Theme-layout
  state is also left unchanged when its values did not change.

## [1.5.3] - 2026-12-18

### Reverted

- Reverted the 1.5.2 mirrored program-feed changes. Program feed JPEG quality,
  frame limits and stream-resolution canvas behavior return to the previous
  v1.5.1 behavior.

## [1.5.1] - 2026-12-18

### Fixed

- Restored the exact initial shadcn/ui stage display matching the supplied
  screenshots: STAGE reference rail, NKJV/subtitle metadata, right-aligned
  timer, NEXT panel and Notes panel.
- Scene canvas right-click actions now work: the menu is mounted inside the
  dialog layer, so options are clickable and dismiss correctly.
- Alt-drag cropping now shades each trimmed side in amber and switches the
  selection border to amber while cropping.

## [1.5.0] - 2026-12-18

### Added

- Scene canvas multi-selection: Shift/Ctrl-click objects or drag a marquee on
  an empty canvas, with selection outlines for every chosen element.
- OBS-style direct cropping: hold **Alt** and drag a crop-capable element's
  selection handle; percentage crop fields remain available in Properties.
- Scene canvas right-click context menu: Edit text, Cut/Copy/Paste, Duplicate,
  Group/Ungroup, layer ordering, Lock/Hide, Delete, Select all, Add and Fit.

### Fixed

- Inline static-text editing no longer shows a black block or mirrored text;
  the canvas copy is hidden while a translucent editor overlay is active.
- Scene animations now restart on scene activation or animation changes and
  play for non-loop presets in the editor, preview and live surfaces; ordinary
  text edits do not restart them.

### Changed

- Stage display uses the first shadcn/ui stage redesign after the original
  design.

## [1.4.0] - 2026-12-18

### Added

- Slide settings → Background blur (0–40px) for theme backgrounds on Program,
  Audience, LED wall, scene renderer and selector previews.
- LED wall slide-settings parity: shared top/main/bottom renderer, Bible/song
  custom backgrounds, zone visibility/placement, 30%-of-opacity scrim,
  clean reference/version text and full-slide countdown.
- Scene editor source cropping (left/right/top/bottom), image blur and shape
  blur, plus solid/linear/radial gradient fills and fill opacity for shapes.
- Scene element grouping (Shift/Ctrl-click layers, Group/Ungroup, grouped
  movement and naming) and element/group animations: fade, slide, zoom, pulse,
  float, spin and shake with duration, delay, easing and loop controls.
- Double-click static text directly on the scene stage to edit it.

### Fixed

- Grouped (“Close to main”) slide bands now re-fit immediately when the font
  size is changed again; the fit no longer depends on the previous text height.
- Confidence-monitor audio is now applied at app launch and remains active
  across modal open/close instead of relying on Settings or Streaming modals.

### Changed

- Restored the earlier pre-shadcn stage-confidence display design.

## [1.3.0] - 2026-12-17

### Added

- Slide settings → Sections now offers two top/bottom band placements, each
  shown as a clickable skeleton preview:
  - **Close to main** groups the top and bottom bands around the main text.
  - **Screen edges** is the current/default edge layout.
  The setting is stored per theme like the other slide settings and applies to
  Preview, Program and Audience output.

## [1.2.3] - 2026-12-17

### Fixed

- Persist theme/scope custom backgrounds across app restarts. MediaVault blob
  URLs stored inside Bible/song slide overrides are now rebound to fresh
  object URLs on launch; previously they became stale blobs and the Inspector
  showed "Theme default" with a broken selector image. If a stale blob can no
  longer be resolved, only the background override is removed so the theme's
  default background returns while other typography/opacity overrides remain.

## [1.2.2] - 2026-12-17

### Fixed

- The slide selector cards now use the same effective-background resolution as
  the Program/Audience canvases: selected-slide, item, every-slide and theme
  backgrounds (images and videos) all appear, with the theme's text colour,
  font and italic setting. Previously the selector only checked slide/item/
  global layers and stayed black for theme backgrounds.

## [1.2.1] - 2026-12-17

### Fixed

- Each theme now keeps its own Bible and song slide settings. Selecting another
  theme uses that theme's background, opacity and typography defaults; reset
  only resets the applied theme's current section.
- Slide-settings image/video backgrounds now apply to the active theme scope,
  with an explicit media kind so uploaded images no longer fail as videos.
- Backgrounds/media-tab actions are service backgrounds only (every slide,
  this item, or selected slide) and no longer edit themes or slide settings.
  The selected-slide layer takes priority regardless of image/video kind.
- Background opacity and main text colour now reach Program and Audience
  rendering, including far mode; added the Italic main text setting.
- Migrates old shared Bible background stamps and restores built-in theme
  backgrounds overwritten by the old every-slide image action.

## [1.2.0] - 2026-12-17

This is the first release after the broadcast, scenes, presentation and audio
work completed in December 2026. It includes all commits after the historical
`v1.1.0` tag.

### Added

- Broadcast diagnostics: per-session/process IDs, startup/readiness timings,
  encoder queues, dropped frames/packets/bytes, transport latency, audio clock
  drift, A/V offset, FFmpeg errors, codec/MediaRecorder metadata and recording
  finalization status, wired into the active monitoring path.
- Presentation Editor with editable text/image/video/shape objects and
  independent presentation documents; Bible passages can now be turned into
  normal editable presentations (`Make presentation`), one slide per verse.
- **All books** tab in the Bible browser (66 books), alongside the Old and New
  Testament tabs.
- Broadcast scenes: scene compositor/editor, camera, display, window, video,
  audio-input, media, NDI, browser and nested-scene sources; shared program
  composite for Audience/LED outputs and the local program feed.
- Native C broadcast engine with FFmpeg supervision, encoder probing/hardware
  fallback, LUT support and real stream/recording regression and soak tests.
- Resilient WebCodecs and FFmpeg streaming paths with timestamped A/V sync,
  delay, drift correction, backpressure and reconnect handling.
- Scene audio routing: media elements and scene audio inputs mix to the main
  broadcast track, meters and confidence Monitor; live volume updates and
  microphone fallback do not stop the shared scene track.
- NDI receiver manager (shared per-source lifecycle, recovery, quality/fps
  settings) and OBS reconnect/re-provision/lifecycle improvements.

### Changed

- Introduced explicit versioning: `VERSION`, this changelog,
  `scripts/version.cjs`, `npm run version:check`, and tag-driven GitHub
  releases. Release tags must match the package version.
- Recording-end events and stop results now report failure explicitly when an
  encoder error exists.

### Fixed

- Scene media audio no longer disappears after changing its volume or showing
  the livestream on the audience output; scene tracks are not stopped when a
  new MediaStream wrapper references the same destination track.
- Scene audio is now present on broadcast meters and the confidence Monitor.
- Scene editor NDI/OBS settings, presentation backgrounds after restart,
  numbered Bible book names, and native engine shutdown/orphan handling.

## [1.1.0] - 2026-12-06

- Package metadata raised from 1.0.0 to 1.1.0 at commit `0dd3834` after the
  broadcast pipeline, OBS/NDI integration, Bible browser and presentation
  features. (The historical `v1.1.0` Git tag points at the earlier interface
  baseline from 2026-11-17; it was left in place rather than rewritten.)

## [1.0.0] - 2026-10-16

- Initial Live Psalms release: offline songs, Bible and media library, stage
  and audience displays, and the first OBS/streaming workflow.

[1.5.29]: https://github.com/vista-chris/live-psalm/compare/v1.5.28...v1.5.29
[1.5.28]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.28
[1.5.27]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.27
[1.5.26]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.26
[1.5.25]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.25
[1.5.24]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.24
[1.5.23]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.23
[1.5.22]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.22
[1.5.21]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.21
[1.5.20]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.20
[1.5.19]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.19
[1.5.18]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.18
[1.5.17]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.17
[1.5.16]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.16
[1.5.15]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.15
[1.5.14]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.14
[1.5.13]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.13
[1.5.12]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.12
[1.5.11]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.11
[1.5.10]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.10
[1.5.9]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.9
[1.5.8]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.8
[1.5.7]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.7
[1.5.6]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.6
[1.5.5]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.5
[1.5.4]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.4
[1.5.3]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.3
[1.5.1]: https://github.com/vista-chris/live-psalm/compare/v1.5.0...v1.5.1
[1.5.0]: https://github.com/vista-chris/live-psalm/releases/tag/v1.5.0
[1.4.0]: https://github.com/vista-chris/live-psalm/releases/tag/v1.4.0
[1.3.0]: https://github.com/vista-chris/live-psalm/releases/tag/v1.3.0
[1.2.3]: https://github.com/vista-chris/live-psalm/releases/tag/v1.2.3
[1.2.2]: https://github.com/vista-chris/live-psalm/releases/tag/v1.2.2
[1.2.1]: https://github.com/vista-chris/live-psalm/releases/tag/v1.2.1
[1.2.0]: https://github.com/vista-chris/live-psalm/releases/tag/v1.2.0
[1.1.0]: https://github.com/vista-chris/live-psalm/releases/tag/v1.1.0
[1.0.0]: https://github.com/vista-chris/live-psalm/releases/tag/v1.0.0
