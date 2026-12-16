# Live Psalm 2.0

A native desktop application for worship presentation and media production, built with **Rust** and **Slint** for **Windows** and **Linux**. This repository contains the **Phase 1 native foundation**, the **Phase 2 Rust/Slint UI migration** and the **Phase 3 presentation and worship management subsystem** (presentations, songs, offline Bible, service planning, Preview/Program, native rendering, output windows and portable projects).

The complete legacy **Live Psalms 1.1.0** Electron/React application is preserved unchanged in [`live-psalm/`](live-psalm/) as a reference. It is outside the Cargo workspace and is not a runtime dependency of Live Psalm 2.0.

![Live Psalm 2.0 restored Live Psalms studio shell in the dark theme](docs/fidelity/screenshots/after-studio-songs.png)

**Current status and fidelity record:**

- [Project status](PROJECT_STATUS.md) — current phase, verification results and phase boundary.
- [UI fidelity audit](UI_FIDELITY_AUDIT.md) — original-vs-current deviation audit against the legacy repository.
- [Fidelity corrections](UI_FIDELITY_CORRECTIONS.md) — what was restored and the remaining residual deviations.
- [Visual comparison](UI_VISUAL_COMPARISON.md) — before/after screenshots and evidence limitations.

The active UI is the restored Live Psalms shell (header, six-tab library, three-monitor studio, Service panel, production bar and native editors/dialogs), not the earlier Phase 2 module-based redesign. Presentation editing, live Preview/Program controls, transition selection, native output windows and display enumeration are connected to the Phase 3 engines. The advanced media graph, broadcasting, recording and NDI remain deliberately out of scope for Phase 3 and report explicit unavailable feedback.

## Foundation at a glance

- Native Rust/Slint application with the restored Live Psalms shell, original dark/light tokens, bundled Inter font, and native editors/dialogs. The earlier Phase 1 Overview/Diagnostics pages are no longer the active UI.
- Rust application core that owns one authoritative state and coordinates startup, subsystem registration, configuration, storage, logging, command handling, events and graceful shutdown.
- Typed in-process command/event architecture with correlation ids, typed results, failure events, bounded queues and state resynchronisation.
- Versioned TOML preferences with atomic writes, migration, corrupt-file quarantine, backups and future-version refusal.
- SQLite database with checksummed migrations, pre-migration backups and a real session journal.
- Structured `tracing` logs: daily JSONL files plus compact stderr.
- Windows and Linux platform adapters: OS identity, native directories, shutdown signals, and contracts for window management, display/device enumeration and notifications.
- No Electron, Chromium, Tauri, WebView, HTML/CSS/JS frontend, browser capture APIs, or application HTTP server.

## Workspace

```
apps/live-psalm/        application entry point, core↔UI bridge, CLI
crates/app-core/        runtime, bootstrap, command actor, lifecycle, shutdown
crates/app-state/       authoritative state, lifecycle state machine, snapshots
crates/app-events/      typed events, correlation ids, bounded event bus
crates/app-commands/    commands, handlers, typed results and errors
crates/app-config/      versioned TOML preferences, migration, atomic saves
crates/app-logging/     structured tracing setup and flush guard
crates/storage/         SQLite migrations, backups, session journal and content documents
crates/content/         Phase 3 presentation, editor, song, Bible, service, runtime, output and project domain
crates/render/          Native tiny-skia/ab_glyph/image slide, stage, transition and output rendering
crates/platform/        Windows/Linux adapters, display enumeration and native interfaces
crates/ui/              Slint .slint views/components + Rust UI adapter
crates/ui-models/       read-only UI projection and event reducer
scripts/                native dependency guard and Linux launch smoke test
docs/phase-1/           audit, architecture, dependencies, builds, results
docs/phase-3/           implementation and test reports for presentations and worship management
live-psalm/             frozen legacy Electron app (reference only)
```

## Quick start (Linux)

Prerequisites: Rust 1.95+, `build-essential`, `pkg-config`, `libfontconfig1-dev` (or `libfontconfig-dev`), and desktop X11/Wayland runtime libraries. See [Linux build instructions](docs/phase-1/BUILD_LINUX.md).

```bash
cargo build -p live-psalm
cargo run -p live-psalm
```

Headless/remote machines can use `SLINT_BACKEND=winit-software`.

### Linux installer (.deb)

A Debian/Ubuntu installer is built with:

```bash
./scripts/build-linux-deb.sh
```

The resulting package is written to `dist/` and is installed with:

```bash
sudo apt install ./dist/live-psalm_0.1.0_amd64.deb
```

The package installs the release binary, desktop entry, hicolor icons and
documentation. The current amd64 artifact was built on Ubuntu 26.04 and
requires glibc 2.43 or newer; rebuild with the script on an older distribution
to target its glibc. See [docs/phase-3/INSTALLER.md](docs/phase-3/INSTALLER.md).

## Quick start (Windows)

Prerequisites: Rust 1.95+ with the `stable-msvc` toolchain and Visual Studio Build Tools (C++ workload + Windows SDK). No Node, WebView2, or browser is needed. See [Windows build instructions](docs/phase-1/BUILD_WINDOWS.md).

```powershell
cargo build --release -p live-psalm
.\target\release\live-psalm.exe
```

## Verification commands

```bash
./scripts/check-no-browser-deps.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p live-psalm
./scripts/smoke-linux.sh
```

`live-psalm --smoke-test` is the verification mode used by the smoke script: it opens the real native window, initializes the core, closes after 1.5 seconds, and succeeds only if the core reports a clean shutdown.

## Documentation

| Document | Contents |
| --- | --- |
| [Repository audit](docs/phase-1/AUDIT.md) | Legacy structure, functionality, reusable models/algorithms, dependency removals, migration risks |
| [Architecture](docs/phase-1/ARCHITECTURE.md) | Crate boundaries, runtime topology, commands/events, config, storage, logging, platform layer, shutdown |
| [Dependencies](docs/phase-1/DEPENDENCIES.md) | Direct/transitive dependencies, licences, system requirements, exclusions |
| [Linux build](docs/phase-1/BUILD_LINUX.md) | Packages, build/run, data paths, tests, troubleshooting |
| [Windows build](docs/phase-1/BUILD_WINDOWS.md) | Toolchain, build/run, data paths, verification checklist, troubleshooting |
| [Test results](docs/phase-1/TEST_RESULTS.md) | Commands run and observed results |
| [Known limitations](docs/phase-1/KNOWN_LIMITATIONS.md) | What is not implemented or not verified yet |
| [Acceptance criteria](docs/phase-1/ACCEPTANCE.md) | Evidence for each Phase 1 completion criterion |

## Configuration and data

Linux uses XDG paths (for example `~/.config/live-psalm/config.toml`, `~/.local/share/live-psalm/live-psalm.db`, `~/.local/state/live-psalm/logs/`); Windows uses `%APPDATA%\Live Psalm\config` and `%LOCALAPPDATA%\Live Psalm\{data,cache,logs}`. `LIVE_PSALM_CONFIG_DIR`, `LIVE_PSALM_DATA_DIR`, `LIVE_PSALM_CACHE_DIR`, `LIVE_PSALM_LOG_DIR` and `LIVE_PSALM_LOG` override them.

Phase 3 persists its content in SQLite (schema v2). The portable project format is
`live-psalm-project` version 1. Bible translations whose licence metadata does
not permit redistribution are never included in project exports; only passage
references travel. See [docs/phase-3/IMPLEMENTATION_REPORT.md](docs/phase-3/IMPLEMENTATION_REPORT.md)
and [docs/phase-3/TEST_REPORT.md](docs/phase-3/TEST_REPORT.md).
