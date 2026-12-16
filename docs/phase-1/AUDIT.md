# Phase 1 Repository Audit

**Audit date:** 2026-12-14  
**Scope:** the complete repository before Phase 1 changes. The legacy application is at `live-psalm/`; the repository root contained only editor/CI metadata and the legacy directory.

No legacy file was modified or deleted during Phase 1. The legacy application stays isolated from the Cargo workspace (`exclude = ["live-psalm"]`) and remains available as the behavioural reference for later phases.

## 1. Existing repository structure

```
.
├── .editorconfig
├── .github/workflows/ci.yml        # expected the Phase 1 Rust workspace
├── .gitignore
└── live-psalm/                     # legacy Live Psalms 1.1.0 (reference only)
    ├── package.json / package-lock.json / vite.config.ts / tsconfig.json
    ├── electron/                   # 7 CommonJS modules, Electron main/preload/services
    ├── native/                     # C engine, frame hub, NDI receiver, NDI headers
    ├── src/                        # React + TypeScript operator UI and libraries
    │   ├── components/             # 43 TSX components incl. shared UI primitives
    │   ├── data/bibles/            # 30 translations + manifest (~130 MB JSON)
    │   ├── presentation/           # presentation document editor/model (19 files)
    │   ├── scene/                  # scene document editor/model (15 files)
    │   ├── services/               # 24 storage/broadcast/media/streaming services
    │   ├── hooks/ lib/ types/ utils/
    │   └── App.tsx                 # 3,371-line operator state owner
    ├── tests/                      # 20 Vitest/Node/native test files
    ├── build/ public/ scripts/     # packaging, icons, launcher
    └── docs/                       # existing audit, architecture, design system, etc.
```

The root CI workflow already referred to `apps/live-psalm`, the eleven crate directories, `scripts/check-no-browser-deps.sh` and `scripts/smoke-linux.sh`. Those paths did not exist; Phase 1 creates them.

## 2. Existing application and technology

| Layer | Legacy implementation | Evidence |
| --- | --- | --- |
| Desktop shell | Electron 32, one large main process (`electron/main.cjs`, 2,940 lines), preload bridge, local auth, encoder config, OBS bridge/service, SSE hub | `package.json`, `electron/*.cjs` |
| Renderer | React 18, TypeScript 5.6, Vite 5, Tailwind 3.4, Radix/shadcn-style primitives | `package.json`, `src/components/*` |
| Operator state | `src/App.tsx` owns service, preview/program and most UI state; event bus mirrors state across windows | `src/App.tsx`, `src/services/broadcast.ts` |
| Presentation | Self-contained versioned presentation documents (text/image/shape/video objects, themes, slides, transitions, layouts) | `src/presentation/types.ts` |
| Scenes | Versioned scene documents (text/image/shape/camera/capture/media/scene/browser/presentation elements) | `src/scene/types.ts` |
| Native engine | C media supervisor + FFmpeg; SSE2 compositor; frame hub; NDI receiver | `native/live_psalms_engine.c` (2,561 lines), `frame_hub.c`, `ndi_receiver.c` (978 lines) |
| Persistence | Browser `localStorage` documents and IndexedDB media blobs; no SQLite | `docs/ARCHITECTURE.md` §8, `docs/AUDIT.md` M13 |
| Streaming | FFmpeg child processes, renderer MediaRecorder/WebCodecs, RTMP output, recording | `docs/ARCHITECTURE.md` §4 |
| Network output | LAN HTTP/SSE server on port 8080 with role tokens; browser-based audience/stage/LED/OBS output pages | `electron/main.cjs`, `electron/local-auth.cjs`, `docs/IPC_PROTOCOL.md` |
| Build | npm/Vite/electron-builder; Windows NSIS/portable and Linux `.deb`; Node 20 | `package.json`, `docs/BUILD_AND_RELEASE.md` |

### Existing functionality (legacy)

The legacy README and source describe a broad production suite: service/playlist management, song library, 30 offline Bible translations (28 English + 2 Swahili) with parallel display, announcements/ticker, media vault, presentation editor, scene editor and multiview, preview/program transitions, audience/stage/LED/OBS outputs, countdown, stage messages, streaming and recording, NDI input, and LAN display links.

### Existing integrations

- Electron IPC with an allow-listed preload bridge and sender checks.
- LAN HTTP server + server-sent events for display clients and OBS browser sources.
- OBS Studio WebSocket v5 client with authentication, challenge/response and idempotent source provisioning.
- FFmpeg and external encoders discovered on `PATH`; C encoder supervisor with bounded relay and signal handling.
- NDI 6 runtime loaded dynamically on Linux (NDI audio not captured).
- Browser `localStorage`/IndexedDB; user documents directory for OBS text files.
- Native engine capabilities: encoder probing, scene streaming, recording, compositor benchmark/selftest, MJPEG fan-out.

The legacy `docs/AUDIT.md` records 41 findings and their status. Open items relevant to the rewrite include SQLite persistence, a native audio engine, NDI audio, Wayland capture, GPU compositing and a two-hour production soak.

## 3. Reusable models and algorithms

These are inputs for later phases; none is copied into Phase 1 because the task explicitly excludes Phase 2+ features.

| Asset | Location | Why it is valuable | Porting consideration |
| --- | --- | --- | --- |
| Presentation document v1 | `src/presentation/types.ts`, `defaults.ts`, `layouts.ts`, `geometry.ts` | Complete object model: text/image/shape/video, logical 1920×1080 canvas, transitions, theme snapshot, immutable slide payloads | Re-express as Rust/Serde types with the same version number; validate normalisation rules from `defaults.ts` before accepting legacy files |
| Presentation editor helpers | `src/presentation/color.ts`, `raster.ts`, `pdf.ts`, `bridge.ts` | Colour handling, raster output, PDF import bridge | `pdf.ts`/raster may depend on browser APIs; evaluate a native renderer later |
| Scene document v1 | `src/scene/types.ts`, `presets.ts`, `sources.ts`, `render.ts` | Typed scene elements, source bindings, transitions, logical canvas | `browser` element conflicts with the native-only product requirement; redesign that element later |
| Scene editing | `src/scene/editing.ts` | Snapping, alignment, clipboard and grouping rules | Pure geometry is portable; tests `scene-editing.test.ts` are useful oracles |
| Service and library types | `src/types/presentation.ts` | Songs/sections, slides, playlist items, quick pins, service package, themes, announcements, church profile, app settings, broadcast state | Contains both durable data and UI-only flags; split before designing the SQLite schema |
| Storage keys and formats | `src/services/storage.ts`, `broadcastStudioStorage.ts`, `mediaVault.ts` | `localStorage` keys (`live_psalms_*`), versioned service package, IndexedDB blob IDs, custom Bibles | Cannot be read from a native process directly; a later phase needs an explicit import/export path from the legacy app |
| Bible library | `src/data/bibles/manifest.json` + 30 JSON files | Offline corpus, IDs, abbreviations, file names, book/chapter/verse shape | ~130 MB; licensing of individual translations must be reviewed before redistribution; use streaming/on-demand loading |
| Broadcast contract | `src/services/broadcast.ts` | `BroadcastMessageType` union and payload fields; append-only protocol discipline | The transport is browser-bound (BroadcastChannel/IPC/SSE). Keep the message semantics, replace transport with typed in-process events only |
| Async/external I/O rules | `src/services/framePacing.ts`, `audioClockDrift.ts`, `encoder-config.cjs` | Pure, already-tested pacing, drift and encoder validation rules | Good Rust unit-test candidates when the media phases start |
| Interface tokens | `docs/design-system.md`, `src/utils/uiTheme.ts` | Neutral graphite, state-only colour, typography/density rules | Phase 1 reuses the design principles in Slint components; no CSS copied |
| Native supervisor lessons | `native/live_psalms_engine.c`, `frame_hub.c` | Bounded relay, signal escalation, process-group reaping, fan-out backpressure | Rebuild behind Rust ownership rather than transliterating C |

## 4. Dependencies that must not appear in Live Psalm 2.0

The following are legacy-only and are not dependencies of the Rust workspace:

- Electron, electron-builder, Chromium, Node runtime and Node built-ins in the renderer.
- React, React DOM, Vite, Tailwind CSS, PostCSS, Radix UI, Lucide, class-variance-authority, clsx, tailwind-merge, react-resizable-panels.
- `index.html`, JSX/TSX, CSS and browser asset pipelines.
- Electron custom protocols, preload/contextBridge, webviews, browser windows, `<webcam>`/`getUserMedia`/screen-capture APIs, WebCodecs/MediaRecorder, BroadcastChannel, `localStorage`, IndexedDB, View Transitions API.
- The Electron LAN HTTP/SSE server as an application-internal communication bridge.
- npm packages generally, as runtime dependencies of the native application.

The frozen legacy app still contains these files under `live-psalm/` intentionally. The native workspace is checked by `scripts/check-no-browser-deps.sh`.

Slint's Linux/winit backend pulls a small transitive helper crate named `webbrowser`, used by Slint only to open a URL through the operating system when a UI link is activated. Live Psalm defines no links, exposes no browser API, and does not embed a browser runtime or WebView. This is documented in [DEPENDENCIES.md](DEPENDENCIES.md).

## 5. Functionality that must be reconstructed natively

Phase 1 intentionally reconstructs only the foundation. The following product capabilities are **not** implemented yet and are listed so that their absence is explicit:

- Service/playlist, song, Bible, media, presentation and scene authoring/presentation.
- Preview/program ownership, output windows, screen routing, transitions and stage displays.
- Audio/video capture, CPAL integration, wgpu compositor, FFmpeg pipeline, recording, streaming, OBS, NDI, LAN display clients.
- User data migration from Electron `localStorage`/IndexedDB.
- Web-based browser sources and LAN browser displays have no native equivalent yet; they need a deliberate native design (or removal) in a later phase.

Phase 1 does reconstruct/establish: native window, theme system, reusable Slint components, navigation, command/event core, authoritative state, versioned preferences with persistence, SQLite with migrations, structured logging, platform directory/identity adapters, OS shutdown handling, and tests.

## 6. Migration and compatibility risks

1. **User data is trapped in browser storage.** `localStorage` and IndexedDB live in the Electron profile. SQLite starts empty in Phase 1. A later import path must read an exported legacy package rather than pretending existing data migrates automatically.
2. **Schema mismatch.** Legacy data is versioned JSON with permissive, normalising loaders (presentations, scenes, service data). Rust deserialisation should default/reject deliberately and expose migration diagnostics; do not silently drop unknown fields.
3. **Browser-only capabilities.** Browser scene sources, LAN browser displays and OBS browser sources cannot be carried into a native-only UI. Replacing them affects workflows and is a product decision, not just a port.
4. **Bible corpus size and licensing.** About 130 MB of JSON would inflate startup/memory if eagerly parsed. Translation licensing must be checked before shipping the corpus in a new binary.
5. **Platform media parity.** The legacy C engine and NDI receiver are Linux-oriented; Windows relies on different FFmpeg paths. A native media phase must set an explicit Windows/Linux capability matrix.
6. **Native graphics stack.** Slint renders the control UI; wgpu is reserved for a future media engine. Output surfaces (audience/stage/LED) need a separate renderer/window strategy that does not reintroduce WebView.
7. **Filesystem/package identity.** Windows paths (`%APPDATA%`, `%LOCALAPPDATA%`) and Linux XDG paths differ from Electron's `userData`. A future import must locate the legacy profile explicitly.
8. **Release identity and licensing.** Slint is dual/commercial-licensed (`GPL-3.0-only` or Slint royalty-free/software licences); this differs from the legacy project's MIT licence and must be resolved before distribution. The existing app icons/branding were not copied into the native workspace.
9. **Legacy nested repository.** `live-psalm/` contains its own `.git` directory and is untracked in the outer repository. Leaving it in place preserves history/reference but means the outer repository must keep it excluded from Cargo and avoid accidental deletion.
10. **Platform support honesty.** Phase 1 was built and launched on Linux in this environment. Windows code paths and CI build are configured but Windows launch is not verified here; see [ACCEPTANCE.md](ACCEPTANCE.md).
