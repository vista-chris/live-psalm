# Building and Running on Windows

Phase 1 targets 64-bit Windows 10/11. The Windows adapter, startup path, configuration/storage directories and metadata are implemented, and the repository CI has a Windows format/lint/test/build job. **A Windows build and launch were not executed in this Linux environment**; see [ACCEPTANCE.md](ACCEPTANCE.md) for the verification status.

## 1. Prerequisites

1. **Visual Studio Build Tools 2022** (or Visual Studio 2022 with the Desktop development with C++ workload):
   - MSVC v143 C++ x64 build tools
   - Windows 10/11 SDK
   - A C compiler is required for the bundled SQLite source in `rusqlite`.
2. **Rust 1.95 or newer** with the `stable-x86_64-pc-windows-msvc` toolchain:

```powershell
winget install --id Rustlang.Rustup -e
# open a new PowerShell window, then:
rustup default stable-msvc
rustup component add rustfmt clippy
rustc --version   # must report 1.95 or newer
```

3. Optional: **Git for Windows** if you want to run the Bash-based native dependency guard locally. The app itself does not need Git, Node.js, WebView2, Electron, Chromium, `pkg-config`, or Fontconfig on Windows.

## 2. Build

From the repository root in PowerShell:

```powershell
cargo build -p live-psalm
cargo build --release -p live-psalm
```

Outputs:

- `target\debug\live-psalm.exe`
- `target\release\live-psalm.exe`

## 3. Run

```powershell
.\target\release\live-psalm.exe
```

- The native Slint window uses winit on Windows. `--help`, `--version` and `--smoke-test` are available.
- If a machine has no usable graphics driver, force the software renderer for verification:

```powershell
$env:SLINT_BACKEND = "winit-software"
.\target\debug\live-psalm.exe --smoke-test
```

- `--smoke-test` creates the real window, initialises the core, closes after 1.5 seconds, and exits successfully only when the core reports a clean shutdown.

### Data locations (defaults)

| Data | Location |
| --- | --- |
| Config file | `%APPDATA%\Live Psalm\config\config.toml` |
| SQLite database | `%LOCALAPPDATA%\Live Psalm\data\live-psalm.db` |
| Migration backups | `%LOCALAPPDATA%\Live Psalm\data\backups\` |
| Cache | `%LOCALAPPDATA%\Live Psalm\cache\` |
| Diagnostic logs | `%LOCALAPPDATA%\Live Psalm\logs\` |

Directory overrides (absolute paths only): `LIVE_PSALM_CONFIG_DIR`, `LIVE_PSALM_DATA_DIR`, `LIVE_PSALM_CACHE_DIR`, `LIVE_PSALM_LOG_DIR`. Logging filter: `LIVE_PSALM_LOG` (default `info`).

```powershell
$env:LIVE_PSALM_LOG = "live_psalm=debug,info"
$env:LIVE_PSALM_DATA_DIR = "D:\LivePsalmData"
.\target\debug\live-psalm.exe
```

Logs are daily rotating JSONL files (`live-psalm.jsonl.<date>`) with a compact stderr mirror.

## 4. Checks and tests

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p live-psalm
```

In Git Bash (or the Windows CI job, which uses `shell: bash`):

```bash
./scripts/check-no-browser-deps.sh
```

The guard checks direct workspace manifests, the resolved lockfile, absence of web frontend assets, and absence of network socket APIs in handwritten Rust. It intentionally ignores the frozen `live-psalm/` Electron reference directory.

## 5. Verification checklist on a Windows machine

1. `cargo test --workspace` passes.
2. `cargo run -p live-psalm -- --smoke-test` creates and closes the window; exit code 0.
3. Launch normally and confirm the Overview page shows Windows and the expected `%APPDATA%`/`%LOCALAPPDATA%` paths.
4. Open Settings, switch to Light, close the window, relaunch: the Light theme and section persist.
5. Confirm `config.toml` and `live-psalm.db` exist at the locations above and the session journal shows a closed previous session after relaunch (Overview).
6. Inspect the newest JSONL log for startup, subsystem initialization, command execution, event publication and shutdown records.

## 6. Troubleshooting

| Symptom | Action |
| --- | --- |
| `link.exe` not found or linker errors | Install Visual Studio Build Tools with the MSVC C++ x64 workload and Windows SDK, then open a new shell |
| `no default toolchain` / GNU toolchain active | `rustup default stable-msvc` |
| Antivirus/SmartScreen warning | Phase 1 produces an unsigned developer build; signing and installer packaging are not part of Phase 1 |
| Window fails to start in a remote/headless session | Set `$env:SLINT_BACKEND = "winit-software"`; remote sessions still need an interactive desktop |
| Config from a newer build | The current build refuses to modify it; use the newer build or set `LIVE_PSALM_CONFIG_DIR` |
| Preferences not persisting | Ensure `%APPDATA%` is writable or override `LIVE_PSALM_CONFIG_DIR` |

## 7. Not included in Phase 1

No installer, MSIX, code signing, auto-update, tray integration, native notifications, media engine, or Windows packaging. CI builds and tests the workspace but does not launch a GUI on the Windows runner.
