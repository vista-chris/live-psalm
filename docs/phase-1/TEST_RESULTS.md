# Phase 1 Test Results

**Verification date:** 2026-12-14  
**Host:** Ubuntu 26.04, Linux 6.17.0, x86-64  
**Toolchain:** `rustc 1.100.1`, `cargo 1.100.1` (workspace MSRV 1.95, required by Slint 1.19.1)  
**Renderer used for headless launch:** Slint winit backend + software renderer (`SLINT_BACKEND=winit-software`) under Xvfb.

## 1. Command results

| Check | Command | Result |
| --- | --- | --- |
| Dependency guard | `./scripts/check-no-browser-deps.sh` | **Pass** — no banned manifest/lockfile packages, no web frontend files, no network socket APIs |
| Formatting | `cargo fmt --all -- --check` | **Pass** |
| Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | **Pass** — all targets |
| Tests | `cargo test --workspace` | **Pass — 66 tests, 0 failed**, plus doc-tests (0 tests) |
| Debug build | `cargo build -p live-psalm` | **Pass** |
| Native launch smoke | `./scripts/smoke-linux.sh` | **Pass** |
| CLI | `target/debug/live-psalm --version`, `--help` | **Pass** (`live-psalm 0.1.0`; expected usage text) |
| Windows adapter type-check | `cargo check -p platform --target x86_64-pc-windows-gnu` | **Pass** — Windows-specific `tokio::signal::windows` code and directory resolver compile for the Windows target |
| Manual native UI interaction | Xvfb + XTest click sequence, screenshots, structured log/config/session inspection | **Pass** (details in §4) |

### Test breakdown (66 passing)

| Suite / binary | Tests | Focus |
| --- | ---: | --- |
| `app-commands` unit | 9 | Handler registry; theme persistence/correlation; idempotence; persistence failure leaves state/events unchanged; navigation; snapshot resync; shutdown transitions/session close; already-closed session; pre-ready shutdown rejection |
| `app-config` unit | 9 | Defaults; round trip; corrupt/unknown-field quarantine; future-version refusal; v0→v1 migration with backup; validation; atomic replacement failure cleanup; clamping |
| `app-core` integration | 5 | Full bootstrap; subsystems/files/sessions; correlated commands and typed outcomes; restart persistence; failure isolation with correlated `CommandFailed`; corrupt-config boot warning; future-config startup refusal |
| `app-events` unit | 6 | Live delivery/correlation/sequence; history + live subscription with no gap; bounded history; lag instead of unbounded queue; no-receiver emission; revision metadata |
| `app-logging` unit | 3 | Filter validation (including invalid filters rejected); JSONL guard flush contains structured record |
| `app-state` unit | 3 | Lifecycle state machine; setting diff/revision; snapshot completeness |
| `apps/live-psalm` unit | 4 | CLI defaults, `--smoke-test`, help/version, unknown-argument usage error |
| `platform` unit | 9 | Linux XDG defaults/overrides; relative override rejection; missing `HOME`; Windows roaming/local data paths and overrides; directory creation; current adapter identity/capability reporting; shutdown source construction |
| `storage` unit | 8 | Fresh migration + pragmas/foreign keys; idempotent reopen; sessions begin/end/reopen; closed/unknown session errors; pending migration upgrade with `VACUUM INTO` backup; newer-schema refusal; checksum mismatch detection; invalid migration list; failed migration rollback |
| `ui` unit | 3 | Navigation enum round trip; theme choice mapping; correlation shortening |
| `ui-models` unit | 7 | Bootstrap history/activity; settings advance + banner clear; stale event immunity; state resync replacement; notice tone mapping; bounded newest-first activity; duplicate sequence suppression |

## 2. Native launch smoke test

`scripts/smoke-linux.sh` ran `target/debug/live-psalm --smoke-test` in an isolated temporary directory using `xvfb-run`, `SLINT_BACKEND=winit-software`, with `WAYLAND_DISPLAY`/`WAYLAND_SOCKET` cleared so the window is created inside Xvfb. Output:

```
Native launch smoke test passed.
  binary: /home/chris/Desktop/live-psalm-2.0/target/debug/live-psalm
  structured log: live-psalm.jsonl.2026-12-14
  config: created and valid
  session: opened and closed in SQLite
```

The script verified the JSONL log contained `starting Live Psalm`, `application ready`, `smoke-test window has been visible`, `application session ended` and `Live Psalm stopped`, that no `ERROR` record was logged, and that `config/config.toml` and `data/live-psalm.db` were created. `config.toml` was valid on reload.

## 3. Data/log lifecycle observed

A real process run (not the smoke timer) produced this sequence for one session and then a second process using the same directories:

- `starting Live Psalm app_version="0.1.0" ...` → subsystem initialization (`platform`, `logging`, `configuration`, `storage`) → `database migration applied version=1` → `application session started session_id=1` → `application ready revision=1`.
- UI commands from real clicks: `command received` (debug) → `settings applied` → `command completed command="navigate" source="ui" ...` and `command="set_theme" ... source="ui"`.
- SIGTERM: `operating system requested shutdown reason="terminate"` → `settings applied changed=[WindowSize]` → `application session ended session_id=1` → `graceful shutdown accepted session_closed=true` → `Live Psalm stopped final_revision=…`.
- Relaunch: config `theme = "light"`, `active_section = "overview"` were preserved; session 2 started with `previous_session` recorded and session 1 ended; session 2 closed cleanly on shutdown.

## 4. Manual rendered-UI verification

Under Xvfb (1600×1000 screen, 1280×800 window), the real binary was driven with XTest synthetic mouse clicks:

1. **Overview (dark)** rendered with native window, sidebar, status pill, four initialized subsystems, platform/storage/preferences cards, session/runtime facts and local paths.
2. Click **Diagnostics** (x=100, y=182): command `navigate` changed state; the page appeared with 2 activity rows (startup + navigation) and correct counts.
3. Click **Settings** (x=100, y=228): command `navigate` changed state; theme tiles rendered; Dark selected.
4. Click **Light** tile (x=950, y=320): command `set_theme` persisted `theme = "light"`; the whole interface switched palette only after the core event; the Light tile became selected.
5. Click **Overview** (x=100, y=137): returned to Overview in Light; Runtime card showed `Theme Light`.
6. SIGTERM graceful shutdown; config inspected: `theme = "light"`, `active_section = "overview"`, `width = 1280`, `height = 800`.
7. Restart with the same directories: **Overview opened in Light** (restored section and theme); logs showed sessions 1 and 2 both opened and closed.

The window was confirmed by `xwininfo` as `"Live Psalm" 1280x800+0+0`, `Map State: IsViewable`. Screenshots are in [`docs/phase-1/screenshots/`](screenshots/):

- [Overview — dark](screenshots/overview-dark.png)
- [Overview — light](screenshots/overview-light.png)
- [Diagnostics — dark](screenshots/diagnostics-dark.png)
- [Settings — light](screenshots/settings-light.png)

Notes on this run:

- Xvfb has no window manager, so no operating-system title bar/decorations or window-drag behavior were exercised; the native window content and 1280×800 geometry were exercised.
- Under Xvfb without a Wayland display, the software renderer logged only benign X11/Xvfb warnings (XSETTINGS absent, XRandR reporting 0 mm, guessed scale factor 1). No application error occurred.
- In the developer session, a Wayland compositor was active; an early test accidentally opened on that compositor before the script was corrected to clear `WAYLAND_DISPLAY`/`WAYLAND_SOCKET`. The smoke script now isolates Xvfb correctly.

## 5. Build-environment note (local Fontconfig workaround)

This verification host had no passwordless `sudo` and lacked `pkg-config` plus Fontconfig development headers. Slint's Fontique backend requires Fontconfig via `pkg-config` at build time (the `RUST_FONTCONFIG_DLOPEN` workaround is not compatible with Fontique 0.12). To compile locally without modifying the repository or system, a temporary `PKG_CONFIG` shim and symlink to the already-installed `libfontconfig.so.1` were used outside the repo; tests and runtime used the system runtime library. This affects only the local build environment, not the committed workspace. Normal Linux builds must install the documented packages (`pkg-config` and `libfontconfig1-dev`/`libfontconfig-dev`); CI does so explicitly.

## 6. Not verified here

| Item | Status |
| --- | --- |
| Full Windows build and native launch | **Not run** in this Linux environment. Only the Windows platform adapter was cross-checked; CI has a Windows build/test job. See [ACCEPTANCE.md](ACCEPTANCE.md). |
| macOS | Not a target for Phase 1. |
| Release-profile build/installers/code-signing | Not part of Phase 1 and not run. |
| Legacy app test suites (`live-psalm/`) | Not run; the legacy directory was not modified. |
| Real GPU rendering (FemtoVG/OpenGL) | Not exercised; headless verification forced the software renderer. |
| Automated screenshot/click UI test in CI | Not added; CI smoke covers native launch and core shutdown, not pixel assertions. Manual XTest run is recorded above. |
| Accessibility tree and keyboard-only navigation | Not automated in Phase 1 (basic Slint accessible roles/labels exist). |
