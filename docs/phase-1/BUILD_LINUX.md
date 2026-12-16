# Building and Running on Linux

Phase 1 was built, tested and launched on Ubuntu 26.04 (x86-64). Other current x86-64/ARM64 desktop distributions with X11 or Wayland and the libraries below should work; they were not exercised here.

## 1. Prerequisites

### Rust

- Rust **1.95 or newer** stable, with the MSVC-less GNU target on Linux by default.
- Components: `rustfmt`, `clippy`.

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
# open a new shell, or:
. "$HOME/.cargo/env"
rustup component add rustfmt clippy
rustc --version   # must report 1.95 or newer
```

### Native build libraries (Debian/Ubuntu names)

```bash
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config libfontconfig1-dev \
  libfontconfig1 libxkbcommon0 libxkbcommon-x11-0 libx11-6 libxcb1 \
  libxrandr2 libwayland-client0

# Only needed for the headless launch smoke test:
sudo apt-get install -y --no-install-recommends xvfb xauth
```

- `build-essential` compiles the bundled SQLite source used by `rusqlite`.
- `pkg-config` + `libfontconfig1-dev` (on releases where the split package name is used: `libfontconfig-dev`) let Slint's Fontique text backend discover Fontconfig. Runtime loading uses `libfontconfig.so.1`.
- The X11/Wayland/xkbcommon libraries are used by Slint's winit backend.
- On Fedora, install the equivalent `fontconfig-devel`, `pkgconf-pkg-config`, `gcc`, `xkbcommon`, `libX11`, `libXrandr`, `wayland` packages; exact package names vary.
- No Node.js, Chromium, WebView/WebKitGTK, Electron, or browser runtime is required.
- No audio/video device libraries are required for Phase 1 (CPAL/FFmpeg/wgpu arrive in later phases).

## 2. Build

From the repository root:

```bash
cargo build -p live-psalm            # debug binary: target/debug/live-psalm
cargo build --release -p live-psalm  # optimised:  target/release/live-psalm
```

The legacy app in `live-psalm/` is not a workspace member and is not built by these commands.

## 3. Run

```bash
cargo run -p live-psalm
# or
./target/release/live-psalm
```

- The window is native Slint. The default desktop launch selects Slint's winit backend and an available renderer (FemtoVG OpenGL or the software fallback).
- On a machine with no usable OpenGL context or for remote/headless verification, force the software renderer:

```bash
SLINT_BACKEND=winit-software ./target/debug/live-psalm
```

- Use `--help` and `--version` for CLI information.
- The dark theme is the default. The Light theme is available in **Settings** and is stored by the core.

### Data locations (defaults)

| Data | Location |
| --- | --- |
| Config file | `$XDG_CONFIG_HOME/live-psalm/config.toml` or `~/.config/live-psalm/config.toml` |
| SQLite database | `$XDG_DATA_HOME/live-psalm/live-psalm.db` or `~/.local/share/live-psalm/live-psalm.db` |
| Migration backups | `<data dir>/backups/` |
| Cache | `$XDG_CACHE_HOME/live-psalm/` or `~/.cache/live-psalm/` |
| Diagnostic logs | `$XDG_STATE_HOME/live-psalm/logs/` or `~/.local/state/live-psalm/logs/` |

Directory overrides (absolute paths only): `LIVE_PSALM_CONFIG_DIR`, `LIVE_PSALM_DATA_DIR`, `LIVE_PSALM_CACHE_DIR`, `LIVE_PSALM_LOG_DIR`. Logging filter: `LIVE_PSALM_LOG` (default `info`; invalid values fail startup instead of being ignored).

Logs are JSONL, one object per line, rotated daily (`live-psalm.jsonl.<date>`), mirrored compactly to stderr.

## 4. Checks and tests

```bash
./scripts/check-no-browser-deps.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p live-psalm
./scripts/smoke-linux.sh
```

`smoke-linux.sh` runs `target/debug/live-psalm --smoke-test` under `xvfb-run` with isolated temporary directories and `SLINT_BACKEND=winit-software`. The flag asks the real window to close after 1.5 seconds; the script then checks the structured log for startup, ready, session end and stop records, verifies the config and DB artifacts exist, and fails if any `ERROR` was logged. Set `LIVE_PSALM_BIN=/path/to/live-psalm` to test a release binary.

## 5. Troubleshooting

| Symptom | Action |
| --- | --- |
| `pkg-config` or `fontconfig` not found during build | Install `pkg-config` and `libfontconfig1-dev` (or `libfontconfig-dev`) and rebuild |
| Window backend error on a headless machine | Run under `xvfb-run` and set `SLINT_BACKEND=winit-software` |
| `no display` / Wayland/X11 failure | Ensure `DISPLAY` or `WAYLAND_DISPLAY` is set for a desktop session; install the xkbcommon/X11/Wayland runtime libraries |
| Startup reports a newer configuration version | A different (newer) Live Psalm build wrote `config.toml`; the current build refuses to overwrite it. Use the newer build or point `LIVE_PSALM_CONFIG_DIR` elsewhere |
| Startup reports corrupt config | Look for `config.toml.recovered.*.bak` beside the config; the UI shows the warning and defaults were recreated |
| Config directory is read-only | The app cannot persist preferences; make the directory writable or set `LIVE_PSALM_CONFIG_DIR` |
| Missing fonts/garbled text | Install Fontconfig and standard desktop fonts (for example DejaVu or Lato packages) |

## 6. What is not built here

No Windows installer, `.deb`, AppImage, Flatpak, audio/video engine, or packaging pipeline is part of Phase 1. See [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md).
