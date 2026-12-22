# Live Psalms native broadcast engine

## Goal

Render the live broadcast scene **once** with a native GPU renderer and let every
Audience/LED/projector window draw that same program texture. This follows OBS's
projection model rather than re-rendering scenes per display or transporting
JPEG/WebRTC frames between Electron windows.

Current baseline before this work: commit `7d835ca`, tag `v1.5.39`.

The Windows Electron installer was rebuilt after the native-engine work with
renderer `0.30.0` included at `resources/app.asar.unpacked/native/render/`.
The packaged `live_psalms_renderer.exe --status/--selftest` checks were run
against that unpacked artifact (Direct3D 11 hardware, two projectors, rendered
program once, projected pixels match, text pixels present).

Latest installer SHA-256:
`C07B715801EC17835BA29E9D6FBB48BBD2AFAC99AA966EE37E39F06CE0D9B37E`.
Portable SHA-256:
`6535E6FDE30B1FD117AF7EA7543F9E07513F5D8A6F75AB038A66B98138094298`.
These packages were rebuilt after image Gaussian blur and vertical-only shadow
parity, the custom-font fix, the standalone all-live multiview window and
vertical flip; the unpacked 0.30.0 status/self-test checks passed against them.

## OBS model we are following

### Delivered objective coverage

- **Shared program texture / OBS-style projectors:** D3D11 renders the scene
  once into one program texture; multiple native Win32 projectors sample that
  same texture.
- **Video:** local video decodes via Media Foundation, with Electron caching
  blob/data/http media to local files and frame-paced/loop playback.
- **Camera/capture:** default camera devices use Media Foundation; desktop and
  window capture use native GDI BitBlt. Both retry transient failures.
- **Browser/source path:** persistent Chromium browser-source frames are
  published through the loopback LPR1 texture server to native layers.
- **NDI:** existing receiver `/raw` LPR1 frames are ingested on a nonblocking
  socket into a native texture (with reconnect).
- **Presentation/slides:** design-snapshot slides publish through the raw
  texture path; live bound title/content/subtitle/reference/theme text renders
  as native DirectWrite layers.
- **Animation/transitions:** native entrance/loop motion and crossfade,
  slide-out and zoom/fade scene transitions.
- **Audience/LED routing:** mirrored output opens try the native projector on
  the mapped display first, fall back to Electron for unsupported scenes, and
  support per-output removal.
- **Encoder feed:** the native program texture is staging-read back into an
  LPR1 frame server consumed by WebCodecs; if that stream ends, the frame
  canvas falls back to the Electron Broadcast canvas automatically.

Documented fidelity follow-ups (blur on non-image layers, soft text-shadow
blur, direct GPU encoder import, arbitrary theme layouts beyond snapshots)
remain enhancements rather than missing source categories; unsupported scenes
stay on the existing Electron fallback.

- One program compositor owns the scene render.
- Program output is a single GPU texture on one graphics device.
- A projector is a thin window that samples that texture into its own swap
  chain with aspect-preserving scaling.
- Projectors do not own scenes or sources, and a new projector never causes
  sources (camera/browser/media/NDI) to be reopened.
- Preview/editor surfaces are separate consumers; they are not the program
  source of truth.

## Native phases

### Phase 0 — Projection/renderer core (present in `native/render`)

Implemented:

- Direct3D 11 device and HLSL renderer.
- A program render target (optionally DXGI-shared).
- Native scene-layer model (`scene_model.h`): background, solid layers, text,
  normalized rectangles, texture-layer hooks.
- `renderScene()` composites the program **once**, including solid or linear
  gradient backgrounds.
- Direct2D/DirectWrite text and rounded shapes (solid, linear or radial gradient)
  render on the D3D11 device into the program texture.
- Image layers decode through Windows Imaging Component (WIC) into a cached
  Direct2D bitmap, with contain/cover fitting.
- Local video files decode through Media Foundation Source Reader (RGB32
  conversion) into cached Direct2D bitmaps, with frame-duration paced playback
  and looping in the native render loop.
- Default video-capture devices can be opened with Media Foundation device
  sources and decoded into the same bitmap path, with optional mirroring.
- Camera startup/read failures retry device activation after a 2-second backoff
  and the last frame stays visible while waiting; this handles device
  hot-plug/reconnect without permanently disabling the camera layer.
- Desktop/window capture layers use a native GDI `BitBlt` → Direct2D bitmap
  path (`screen:<index>:0` / `window:<hwnd>:0`) with fit/cover sizing.
- Capture startup failures retry after a 2-second backoff; the last frame is
  retained while waiting. This covers window recreation/desktop reattachment.
- NDI sources are supplied by the existing NDI receiver's `/raw` LPR1 endpoint
  and streamed over a non-blocking loopback socket into a GPU texture; RGBA is
  converted to BGRA once per received frame, shared by every projector.
- NDI/raw protocol errors, invalid headers and dropped sockets close the socket
  and retry the same raw URL after a short backoff instead of permanently
  disabling the layer; the last decoded frame remains visible while retrying.
- Browser-source textures follow the same raw path: Electron's Chromium
  browser-source manager publishes captured RGBA frames to a loopback
  `NativeBrowserSourceServer`, and the native renderer consumes its `/raw`
  endpoint. This keeps Chromium for browser execution while the program
  composite/projectors stay native; a fully embedded CEF source is not used.
- Browser capture frames are only published while a native projector is open
  and the persistent source URL is referenced by a visible element in the
  active scene, avoiding IPC copies for idle background webviews.
- Presentation snapshots render through `drawPresentationSlideIntoFrame` into
  an offscreen Chromium canvas and publish the same loopback raw texture path.
  This supports designed presentation snapshots natively in the composite;
  lyric slides and arbitrary theme layouts without snapshots remain on the
  Chromium fallback.
- Text elements bound to `slide.title`, `slide.content`, `slide.subtitle`,
  `slide.reference` and `theme.name` resolve from the live slide/theme state
  and serialize as native text layers. When a presentation snapshot is present,
  slide-bound text is skipped exactly like the Chromium renderer to avoid
  drawing text twice. Countdown bindings still use the fallback.
- Text layers support a rounded background fill (`backgroundColor`,
  `backgroundOpacity`, `radius`) drawn behind the DirectWrite text with the
  element animation opacity applied.
- Operator-uploaded slide fonts are registered with the native renderer as
  DirectWrite custom font files. Electron caches the FontVault data URLs
  (`ttf/otf/woff/woff2`) to local files and sends `register-font ALIAS PATH`;
  native resolves the CSS filename alias to the font's internal family name and
  builds a system+custom font collection for native text layers.
- Italic text is rendered with a DirectWrite italic font style. Letter-spaced
  text and blurred non-image elements are not native yet; the serializer sends
  those scenes to the Chromium fallback instead of rendering a mismatched
  style. Image layers support native Gaussian blur (Direct2D effect cache).
- Presentation snapshots always include their self-contained design
  background, matching Chromium where `showBackground` is ignored whenever a
  snapshot exists; therefore snapshot slides render natively even when the
  element's `showBackground` flag is false.
- While the native projector is open, live slide/theme changes resubscribe the
  native scene sync so bound lyric text and theme bindings refresh in the same
  program texture. Scene updates are serialized through one promise queue so
  concurrent scene-library and presentation events cannot cross-resolve.
- The native control host exposes a loopback `/program/raw` LPR1 frame server
  backed by a GPU staging readback of the program texture. When a native
  projector is open, WebCodecs consumes that stream into a frame canvas and
  encodes the same native program texture the projectors display; otherwise
  the existing Broadcast canvas remains the encoder source.
- Program frame broadcasts use a bounded complete-send loop with a 250 ms
  deadline, so a backpressured encoder client is dropped instead of receiving
  corrupt partial LPR1 frames.
- `renderProjector()` samples that one program texture into a destination
  target, preserving aspect ratio and letterboxing.
- Win32 projector windows, swap chains and a message loop (`--present`).
- Headless self-test (`--selftest`) renders one program texture once and proves
  two independent projector targets receive identical center/corner pixels and
  that DirectWrite text was rasterised into the program texture.
- The control loop repaints animated scenes continuously (~60 fps) and
  evaluates entrance/loop motion from the scene-commit clock.
- On scene commit, cached WIC images, Media Foundation/camera readers, GDI
  capture surfaces and NDI/raw sockets that are no longer referenced by any
  layer are released. This prevents stale source sockets/devices accumulating
  across scene changes.
- Scene commits support native transitions: crossfade, previous-scene slide-out
  and zoom/fade, rendered from a previous-program snapshot at program size.
- Line-oriented control protocol (`--control [--size WxH]`) for the Electron
  host: `scene-begin`, `background`, `layer-solid`, `layer-text`, `layer-image`,
  `scene-commit`, `projector-add fullscreen <index>|window`,
  `projector-clear`, `present`, `quit`. Every state change is acknowledged as
  a JSON line on stdout.

Control protocol encoding:

- Rectangles are normalised (0..1) to the scene canvas.
- Colours are `R G B A` channels in 0..255.
- Text/font values are base64-encoded UTF-8 tokens, so arbitrary scene text is
  safe in the line protocol.
- `layer-text` token order:
  `x y w h fontSize fontWeight align shadow r g b a fontFamilyB64 textB64 [padding lineHeight verticalAlign]`.
- `layer-solid` accepts an optional radius token after the RGBA channels.
- `layer-gradient x y w h FROM_RGBA TO_RGBA ANGLE RADIUS 1|2`
  (`1` linear, `2` radial).
- `layer-image` token order: `x y w h fit pathB64` (`fit 0=contain, 1=cover`).
- `layer-media x y w h fit loop pathB64` attaches a local video; frames are
  advanced on the native scene clock.
- `layer-camera x y w h fit mirror deviceIndex` opens a Media Foundation video
  capture device into a scene layer.
- `layer-capture x y w h fit sourceIdB64` captures a desktop monitor or window.
- `layer-crop INDEX LEFT TOP RIGHT BOTTOM` crops the source content of a layer
  by normalized fractions before fit/cover placement.
- `layer-clip INDEX RADIUS` clips a source layer to a rounded rectangle.
- `layer-blur INDEX SIGMA` applies Gaussian blur to an image layer (cached by
  path + sigma).
- `layer-flip-vertical INDEX 1` flips a source layer vertically in place
  (camera/capture/browser/NDI); combines with horizontal camera mirror.
- `layer-ndi x y w h fit rawUrlB64` reads LPR1 RGBA frames from the local NDI
  receiver raw endpoint.
- `background-gradient FROM_RGBA TO_RGBA ANGLE` sets a linear gradient.
- `layer-animation INDEX PRESET DURATION_MS DELAY_MS LOOP EASING` attaches a
  motion preset to the zero-based scene layer index:
  1 fade-in, 2 slide-left, 3 slide-right, 4 slide-up, 5 slide-down, 6 zoom-in,
  7 pulse, 8 float, 9 spin, 10 shake. Easing: 0 linear, 1 ease-out (default),
  2 ease-in-out.
- `transition TYPE DURATION_MS` sets the next scene-commit transition
  (1 crossfade, 2 slide-left, 3 zoom/fade); omit it for a cut.

Build: `npm run build:native:win` → `native/render/live_psalms_renderer.exe`

The current demo scene uses solid layers. It is intentionally a foundation, not
yet the default Live Psalms projector path.

### Phase 1 — Source texture registry, image decoding and Electron control bridge

Planned:

- GPU texture registry keyed by source ID; layers reference textures.
- Media: foundational local-file video decode/loop is implemented; native
  audio mixing and seeking transport still remain.
- Camera/capture: default Media Foundation capture and GDI desktop/window
  capture are implemented; Chromium device-id mapping, Windows Graphics
  Capture-backed performance, and device hot-plug remain.
- Browser: Chromium source frames now reach the native composite via the
  loopback raw texture server; an in-process CEF renderer, receiver lifecycle
  hardening and audio sync still remain.
- Presentation: design-snapshot slides use the raw texture path; fully native
  slide/theme object rendering is still a follow-up.
- Element/group animation presets and scene-level crossfade/slide/zoom
  transitions are evaluated on the native render clock.
- Scene JSON control protocol generated from the existing SceneDocument model.

### Phase 2 — Electron control bridge and parity switch

Started:

- `electron/native-renderer-host.cjs` owns the renderer process, frames stdout
  JSON events, awaits acknowledgements and implements start/stop, scene apply,
  projector add/clear and present.
- Main-process IPC channels: `native-renderer-status`,
  `native-renderer-ensure`, `native-renderer-scene`,
  `native-renderer-projector-add`, `native-renderer-projector-clear`,
  `native-renderer-present`, `native-renderer-stop`.
- `projector-add bounds x y w h` lets Electron place a borderless native
  projector on the exact display bounds resolved by its existing output mapping.
- `src/services/nativeRendererProtocol.ts` converts a SceneDocument into
  native commands. It returns `supported: false` for unsupported elements so
  the existing Chromium/WebRTC/JPEG path remains the safe fallback.
- Native-supported subset so far: solid/linear-gradient backgrounds, rounded
  rectangles with solid/linear/radial fills, padded plain text with line
  height/vertical alignment, and images (contain/cover).
- Scene canvas backgrounds support image sources (cover-filled over the color
  fallback), including media-vault/blob/data/http images cached by Electron as
  local WIC-readable files.
- Shape layers include rectangles and ellipses (solid, linear and radial
  gradients); ellipse fills are native Direct2D FillEllipse primitives.
- Gradient geometry matches Chromium: scene background gradients run from
  (0,0) to (cos(angle)·width, sin(angle)·height); shape linear gradients use
  a half-length of max(width,height)/2 around the frame centre.
- Native text shadows use the Chromium offset/alpha (vertical-only 4 scene
  pixels, 55% black) but remain a crisp offset draw rather than a
  Gaussian-blurred canvas shadow.
- Normalized crop (`left/top/right/bottom`) is applied natively to bitmap,
  video, camera, capture, browser and NDI source textures, including cover
  fitting inside the cropped region. Image blur is applied natively via a
  cached Direct2D GaussianBlur effect; other blurred elements are rejected so
  they stay on Chromium instead of rendering incorrectly.
- Source layers with a radius use a native Direct2D rounded-rectangle layer
  clip while drawing images, video, camera, capture, browser/presentation raw
  textures and NDI.
- Media-vault, data-URL and http images are resolved by the Electron client and
  cached as content-addressed files through `native-renderer-cache-image` so
  WIC can decode them; the persisted SceneDocument keeps its original asset refs.

Planned:

- Projector commands map existing monitor choices to native windows; per-output
  native close/restore when both Audience and LED are active still needs
  dedicated projector IDs.
- **Settings → Displays → Native program projector (experimental)** opens the
  live scene on the mapped Audience display. While open, active-scene changes
  sync automatically; unsupported scenes close the native projector instead of
  showing stale content.
- When **Show livestream to audience** is enabled, opening the Audience or LED
  output now tries the native shared-texture projector first on its mapped
  display. If the live scene is not in the native subset, it falls back to the
  existing Electron Window/WebRTC/MJPEG feed automatically.
- Audience and LED native projectors are tracked individually: closing one
  sends `projector-remove <index>` and leaves any other native projector and
  the encoder frame server running.
- Electron `ProgramFeedView` becomes a fallback until every element type used
  by a scene is supported natively; then it switches to the native path.
- Preview/editor rendering remains Chromium until native preview surfaces are
  available; preview interaction must not restart native program sources.
- Encoder input from the native program texture is implemented for the
  WebCodecs path while a native projector is open (readback → LPR1 raw stream
  → frame canvas → VideoEncoder). Audio still uses the existing Electron audio
  graph. If the native frame stream ends, the WebCodecs frame canvas falls
  back to copying the Electron Broadcast canvas automatically. A direct GPU
  encoder handoff (instead of staging readback) remains.
- Add native image backgrounds and native media/camera/browser/NDI source
  decoders before widening the auto-switch subset.

### Phase 3 — Packaging/operations

Planned:

- Bundle and verify `live_psalms_renderer.exe` on clean Windows machines.
- Startup self-test, device-loss recovery, monitor hot-plug handling.
- Diagnostics: render FPS, present time, dropped frames, device backend.
- Telemetry and crash cleanup with the existing native supervisor.

## Non-goals for phase 0

- No silent replacement of the current Electron scene path.
- No claim of source parity yet (browser/camera/media/NDI decoders are not in
  the phase-0 binary).
- No new Python/Node runtime dependency; the renderer is C++17 + Win32 + D3D11.

## Why not cross-window Chromium canvas sharing?

A DOM canvas's GPU texture is private to its Chromium compositor. JavaScript
has no API to hand that texture to another Electron BrowserWindow or a native
device without a readback/encode step. OBS avoids that because its main
compositor and projectors live in one native graphics process. Phase 0 builds
that same ownership boundary; phase 1 moves the sources into it.
