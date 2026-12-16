# Live Psalm 2.0 — Phase 1 Dependencies

All direct dependency versions are declared once in the workspace `Cargo.toml`; crate manifests use `workspace = true`. `Cargo.lock` is committed for reproducible application builds. No direct dependency is added speculatively for later phases.

## 1. Direct workspace dependencies

| Crate | Resolved | License (per crate metadata) | Used by | Purpose in Phase 1 |
| --- | --- | --- | --- | --- |
| `slint` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 | `ui`, binary | Compile/run native `.slint` UI; runtime and native winit backend |
| `slint-build` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 | `ui` build script | Compile `.slint` files to Rust at build time |
| `tokio` | 1.54.2 | MIT | `app-core`, `platform`, `app-events`, binary | Multi-thread runtime, bounded mpsc, one-shot replies, broadcast, signals, timeouts |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | config, state, events, commands, storage-facing models, platform, binary | Typed serialisable commands/events/snapshots/config/platform data |
| `toml` | 1.2.3 | MIT OR Apache-2.0 | `app-config` | Human-readable versioned configuration file |
| `rusqlite` (`bundled`) | 0.44.0 | MIT (bundled SQLite is public domain) | `storage` | SQLite connection, transactions, schema migrations, session journal |
| `sha2` | 0.10.9 | MIT OR Apache-2.0 | `storage` | SHA-256 checksums of applied migrations |
| `tracing` | 0.1.44 | MIT | events, commands, storage, core, binary | Structured spans/fields across core, storage, commands, app |
| `tracing-subscriber` | 0.3.23 | MIT | `app-logging` | Env filter, JSON file layer, compact stderr layer |
| `tracing-appender` | 0.2.5 | MIT | `app-logging` | Daily rolling non-blocking file writer + flush guard |
| `chrono` | 0.4.46 | MIT OR Apache-2.0 | config, state, events, storage, commands, UI models | UTC timestamps, local display time, file/backup timestamps |
| `uuid` | 1.29.3 | Apache-2.0 OR MIT | `app-events` | Random v4 correlation identifiers |
| `async-trait` | 0.1.92 | MIT OR Apache-2.0 | `platform` | Object-safe async shutdown-signal source |
| `os_info` | 3.15.0 | MIT | `platform` | OS/distribution name and version for both adapters |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 | most crates | Typed error enums; no stringly error propagation |
| `tempfile` (dev only) | 3.27.0 | MIT OR Apache-2.0 | tests | Isolated temp directories for config/storage/core tests |

`chrono` is built with `clock`, `serde`, `std`; `uuid` with `v4`, `serde`; `rusqlite` with `bundled` and default features disabled; Slint is built with only:

```
std, backend-winit, renderer-femtovg, renderer-software, accessibility, compat-1-18
```

`compat-1-18` is required by Slint 1.19 for forward-compatible API use. `compat-1-2`, system tray, Qt, Skia, wgpu/Vello renderers, live preview and MCP are not enabled.

### Per-crate direct graph

- **`apps/live-psalm`**: `app-core`, `app-commands`, `app-config`, `app-events`, `app-state`, `platform`, `ui`, `ui-models`, `slint` (window/timer APIs), `tokio` (broadcast error matching), `tracing`, `thiserror`.
- **`app-core`**: `app-commands`, `app-config`, `app-events`, `app-logging`, `app-state`, `storage`, `platform`, `tokio`, `tracing`, `thiserror`; dev: `tempfile` (integration tests also use the crate's regular dependencies and the platform/storage/commands/events/config crates directly).
- **`app-commands`**: `app-config`, `app-events`, `app-state`, `storage`, `chrono`, `serde`, `tracing`, `thiserror`; dev: `tempfile`.
- **`app-events`**: `app-state`, `chrono`, `serde`, `tokio`, `tracing`, `uuid`, `thiserror`; dev: `app-config`.
- **`app-state`**: `app-config`, `chrono`, `serde`, `thiserror`.
- **`app-config`**: `chrono`, `serde`, `toml`, `thiserror`; dev: `tempfile`.
- **`app-logging`**: `tracing`, `tracing-subscriber`, `tracing-appender`, `thiserror`; dev: `tempfile`.
- **`storage`**: `rusqlite`, `sha2`, `chrono`, `tracing`, `thiserror`; dev: `tempfile`.
- **`platform`**: `async-trait`, `os_info`, `serde`, `thiserror`, `tokio` (`macros`, `signal`); dev: `tempfile`.
- **`ui-models`**: `app-events`, `app-state`, `app-config`, `chrono`.
- **`ui`**: `slint`, `app-commands`, `app-config`, `app-state`, `ui-models`; build: `slint-build`.

## 2. System and toolchain requirements (not Cargo crates)

| Platform | Requirement | Why |
| --- | --- | --- |
| Both | Rust 1.95 or newer stable (`rustup`, `rustfmt`, `clippy`) | Workspace `rust-version = "1.95"`; Slint 1.19.1 requires 1.95 |
| Windows | MSVC toolchain + Visual Studio Build Tools (C++ workload, Windows SDK) | Native linker and bundled SQLite C build |
| Windows | No WebView2 runtime, Electron, Node, or browser required | Native-only window and renderer |
| Linux | C compiler/build-essential for bundled SQLite | `rusqlite` bundled build |
| Linux | `pkg-config` and Fontconfig development headers (`libfontconfig1-dev` / `libfontconfig-dev`) at build time | Slint's Fontique text backend discovers Fontconfig via `pkg-config`; the runtime library `libfontconfig.so.1` is loaded at run time |
| Linux | Runtime libraries `libfontconfig1`, `libxkbcommon`, `libxkbcommon-x11`, X11/XCB/Xrandr and/or Wayland client libraries | winit backend on X11/Wayland desktop sessions |
| Linux CI/smoke | `xvfb`, `xauth` | Headless native-window smoke test |

Linux `pkg-config`/Fontconfig headers are a build requirement, not a browser dependency. The workspace deliberately does not set `RUST_FONTCONFIG_DLOPEN`: the current Fontique backend imports symbols directly and does not support the dynamic-only path.

## 3. Transitive dependencies and Slint

Slint resolves the large majority of the 581 locked package entries (`Cargo.lock`): native windowing/input (`winit`, X11/Wayland, xkbcommon), font discovery/shaping (Fontique/FontDB, Harfrust, Skrifa), vector/text rendering (FemtoVG/Glow or software, `resvg`/`usvg`), clipboard/accessibility integration, image decoding and ICU data. These are native crates linked into the process; they are not browser or WebView runtimes.

One transitive crate deserves an explicit note: Slint's winit backend depends on `webbrowser` 1.2. It is a small helper that opens a URL in the user's default OS browser when a UI link is activated. Live Psalm defines no URL links, exposes no browser API, and never opens a web view. It is not an Electron/Chromium/WebView engine and cannot render application UI. The dependency guard intentionally checks manifests, the resolved lockfile and workspace source rather than flagging this helper by name alone.

## 4. Deliberately excluded dependencies

No direct or locked dependency exists for:

- Electron, Chromium/CEF, Tauri, Wry/WebView2/WebKitGTK, Servo, JS/TS frontend tooling, React, Vite, Tailwind, Radix, Node.js.
- An HTTP server/client framework (axum, warp, hyper, actix-web, tiny_http, rouille) or an application socket bridge.
- Database ORMs/async SQL layers; `rusqlite` is synchronous and owned by the serial core actor for the tiny Phase 1 dataset.
- `anyhow`/`eyre`; errors are typed. `clap`; the CLI has three simple flags and is tested. `serde_json`; not needed once event/command payloads are typed in-process (JSONL logging uses `tracing-subscriber`'s JSON formatter). 
- wgpu, CPAL, FFmpeg bindings, OBS/NDI/LAN libraries — deferred until their phases and architectural boundaries exist.
- Slint features not required in Phase 1 (Skia, Qt, wgpu/Vello renderers, live preview, MCP, system tray, extra compat modes).

## 5. Dependency policy

1. Add a dependency only with a concrete Phase requirement and a documented boundary; prefer standard library and existing dependencies.
2. Centralise versions and features in workspace `Cargo.toml`; keep `Cargo.lock` updated and committed.
3. Deny `unsafe` in handwritten code; keep dependency APIs behind crate boundaries (`ConfigStore`, `Storage`, `EventBus`, `PlatformAdapter`, `CommandDispatcher`).
4. Run `cargo test`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check` and `scripts/check-no-browser-deps.sh` before merging.
5. Review licences before distribution. **Slint is not MIT-licensed like the legacy app.** Its crate metadata offers GPL-3.0-only or Slint royalty-free/software licences. The project owner must choose and comply with an appropriate Slint licence before shipping binaries. A full transitive licence audit (`cargo-about`/`cargo-deny`) is recommended for the release phase; it was not added in Phase 1 to avoid unnecessary tooling.
