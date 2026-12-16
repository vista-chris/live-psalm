# Phase 1 Acceptance Criteria

**Verdict:** the Phase 1 foundation is implemented and verified on Linux. Criterion 3 (launch on **both** Windows and Linux) is only partially verified in this environment: Linux launch is proven; Windows code paths compile for the adapter and a Windows CI build/test job exists, but a Windows build and launch were not executed. Phase 1 should not be signed off as fully accepted until the Windows smoke/checklist in [BUILD_WINDOWS.md](BUILD_WINDOWS.md) has been run on a Windows machine.

| # | Criterion | Status | Evidence |
| --- | --- | --- | --- |
| 1 | The Rust workspace compiles | **Met** | `cargo build -p live-psalm` succeeds; `cargo test --workspace` compiles all targets; Clippy with `-D warnings` passes; see [TEST_RESULTS.md](TEST_RESULTS.md) §1 |
| 2 | The native Slint application launches | **Met (Linux)** | `./scripts/smoke-linux.sh` passes with a real native window under Xvfb; manual launch captured rendered screenshots and a `1280x800` `"Live Psalm"` X11 window confirmed by `xwininfo` |
| 3 | The application launches on Windows and Linux | **Partially verified** | Linux: verified (criterion 2). Windows: Windows platform adapter type-checks with `--target x86_64-pc-windows-gnu`; Windows CI job runs fmt/clippy/tests/build; **no Windows binary was built or launched in this Linux environment** |
| 4 | Application initialization works correctly | **Met** | Core integration tests assert Ready state/revision 1, subsystem order and readiness, persisted defaults, schema v1, active session, and startup lifecycle event; smoke logs show the same sequence |
| 5 | Commands and events communicate correctly | **Met** | 9 command-handler tests, 5 core integration tests, 6 event-bus tests and 7 UI-model tests; real UI clicks produced correlated `navigate`, `set_theme` commands and confirmed settings events; error path verified via `CommandFailed` with unchanged state |
| 6 | Configuration persists across restarts | **Met** | Config unit tests (round trip, migration, recovery, failure atomicity); core restart test asserts theme, section and window geometry survive; manual UI switched to Light, killed via SIGTERM, relaunched and observed Light restored alongside the same session journal |
| 7 | SQLite initializes and migrations execute | **Met** | Storage tests cover fresh migration, idempotent reopen, rollback, pre-migration backup, checksum enforcement and newer-schema refusal; real launch logs `database migration applied version=1`; sessions are opened/closed and survive reopen |
| 8 | Logging works | **Met** | JSONL log written with startup, subsystem, DB, command, event, shutdown records; smoke script asserts required records and absence of errors; log guard flush test passes; stderr mirror observed |
| 9 | Graceful shutdown works | **Met** | Shutdown handler tests and core tests close the active session row and publish both lifecycle transitions; smoke passes only with clean shutdown; manual SIGTERM path quit the Slint loop, persisted final geometry, closed the session and logged `Live Psalm stopped` |
| 10 | No browser runtime or WebView dependency exists | **Met for the native workspace** | Direct workspace dependencies and `Cargo.lock` contain no Electron/Chromium/Tauri/Wry/WebView/HTTP framework/frontend stack; `scripts/check-no-browser-deps.sh` passes; no HTML/CSS/JS assets under `apps/` or `crates/`; Slint only. The legacy Electron app remains isolated under `live-psalm/` for reference. Slint's transitive `webbrowser` helper (external URL opener, unused) is disclosed in [DEPENDENCIES.md](DEPENDENCIES.md) |

## Acceptance summary

- **Completed criteria:** 1, 2 (Linux), 4, 5, 6, 7, 8, 9, 10. Criterion 2 is verified on Linux only as noted.
- **Partially completed / requires external verification:** 3 (Windows runtime launch).
- **No Phase 2 work was started.** The presence of a crate boundary or interface is not presented as implementation of media, audio, output, OBS, NDI, LAN or content features.

## Reproduction commands

```bash
./scripts/check-no-browser-deps.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p live-psalm
./scripts/smoke-linux.sh
```

Windows verification checklist: [BUILD_WINDOWS.md](BUILD_WINDOWS.md) §5.

## Remaining work before claiming full acceptance

1. On a Windows 10/11 x64 machine with MSVC Build Tools, run the build, tests, `live-psalm.exe --smoke-test`, and the persistence checklist in [BUILD_WINDOWS.md](BUILD_WINDOWS.md).
2. Decide the Slint licence route before distributing binaries.
3. Review [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md) and schedule the next phase explicitly; do not interpret Phase 1 as delivery of the full Live Psalm product.
