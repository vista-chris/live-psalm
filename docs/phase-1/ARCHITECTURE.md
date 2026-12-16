# Live Psalm 2.0 — Phase 1 Architecture

**Status:** implemented and tested foundation (Phase 1 only).  
**Targets:** Windows and Linux.  
**Rendering:** native Slint window. No browser, WebView, HTML/CSS/JS, or application HTTP server.

## 1. Principles

1. **One authoritative owner.** The application core owns `AppState`. The UI receives immutable snapshots and confirmed events; it never keeps a second mutable domain state.
2. **Commands are requests, events are facts.** UI callbacks become typed `AppCommand` values. Handlers validate, persist and apply changes, then publish `AppEvent` values after the change is confirmed.
3. **Persistence precedes publication.** A settings operation writes the versioned config atomically before changing state or emitting an event. A failed command leaves state unchanged and emits `CommandFailed`.
4. **Bounded queues and histories.** Command queue, event bus, replay history and UI activity list all have explicit limits. No unbounded channels or background accumulation.
5. **In-process communication only.** UI↔core uses Tokio channels, event broadcast and shared immutable snapshots. No sockets, HTTP, WebView, or browser messaging.
6. **No premature subsystems.** wgpu, CPAL, FFmpeg, media, OBS, NDI, LAN output, songs/Bible/scenes are not dependencies or code in Phase 1. Their boundaries are described in §11.
7. **Platform logic at the edge.** OS-specific code lives only in `crates/platform`; UI uses Slint's native window owner; core has no `cfg(target_os)` branches.
8. **Errors are visible.** Handlers return typed errors; the core logs them with the correlation id and publishes `CommandFailed`. Corrupt config is preserved before recovery; future versions are refused rather than overwritten.

## 2. Workspace and dependency direction

```
apps/live-psalm
   │  composition root: platform → core → Slint window → callbacks/events → shutdown
   ├── app-core ──────────────┐
   ├── ui ── ui-models        │
   ├── platform               │
   └── app-commands / app-events / app-logging / app-state / app-config / storage

app-core ──► app-commands ──► app-events ──► app-state ──► app-config
   │              │               │
   │              ├──► storage    └── (also re-exports no storage/platform types)
   │              ├──► app-config
   │              └──► app-state
   ├──► app-logging (tracing subscriber + rolling appender)
   ├──► storage (SQLite via rusqlite bundled)
   ├──► platform (Windows/Linux adapters)
   └──► tokio (runtime, bounded mpsc, watch-free broadcast, signal support)
ui ──► slint (compiled .slint UI), app-commands, app-config, app-state, ui-models
ui-models ──► app-events, app-state, app-config
```

| Crate | Responsibility | Does not do |
| --- | --- | --- |
| `apps/live-psalm` | CLI (`--help`, `--version`, `--smoke-test`), platform/core bootstrap, event pump, OS-signal bridge, final geometry, shutdown | Domain rules, storage access, UI component definitions |
| `app-core` | Runtime ownership, logging initialization, ordered subsystem registry/initialization, authoritative state owner, command actor, typed execute/submit API, event subscription, graceful shutdown | Slint, platform-specific code, config parsing details, SQL |
| `app-commands` | Command envelope/kinds, typed errors/outcomes, handler trait, registry, Phase 1 handlers | UI, networking, process entry |
| `app-events` | Typed events, correlation ids, `EventBus` (bounded broadcast + bounded replay history) | State mutation, UI strings except event data |
| `app-state` | `AppState`, lifecycle state machine, revision counter, subsystem summaries, snapshots, settings projection | I/O, channels, platform APIs |
| `app-config` | Config data model, TOML load/save, validation, migration, atomic write, recovery/backup | UI, DB, logging setup |
| `app-logging` | Filter resolution, subscriber with JSONL rolling file + stderr layer, guard | UI, core lifecycle |
| `storage` | SQLite connection, schema migration engine, checksums, pre-migration `VACUUM INTO` backups, session journal | Business data beyond sessions (deliberately minimal) |
| `platform` | Adapter trait, OS identity, directories, window/display/device/notification/shutdown contracts, Linux and Windows adapters | UI windows, media capture, core policy |
| `ui-models` | `UiState` projection and `ActivityItem` formatting, bounded reducer over events | Slint access, commands, authoritative state |
| `ui` | `.slint` components/views, theme, generated Rust UI, `present()`, callback→command wiring | Storage, core access, networking, state ownership |

Each crate uses `[lints] workspace = true`; unsafe code is denied (Slint's generated module has its own reviewed local allow), and common Clippy lints are denied. Dependencies are centralised in the root `Cargo.toml`.

## 3. Runtime and thread topology

```
┌────────────────────────────── UI main thread ──────────────────────────────┐
│ Slint event loop → native window (winit backend, FemtoVG/software renderer)│
│ UiState projection (Arc<Mutex<…>>, mutated only by UI-thread closures)    │
│ callbacks: Navigate / SetTheme → CoreHandle::submit (bounded, non-blocking)│
└───────────────▲───────────────────────────────────────┬────────────────────┘
                │ invoke_from_event_loop(event)         │ try_send(command)
┌───────────────┴───────────────────────────────────────▼────────────────────┐
│ Tokio multi-thread runtime owned by CoreHost                              │
│  command actor (single task, serial) ── AppState, ConfigStore, Storage,    │
│                                            CommandDispatcher, EventBus     │
│  UI event pump task: broadcast::Receiver → invoke_from_event_loop          │
│  OS shutdown listener task: platform signal source → quit_event_loop       │
└────────────────────────────────────────────────────────────────────────────┘
```

- **One actor** processes commands in arrival order. State mutation, persistence and event publication happen under the actor's `Mutex<AppState>`; readers can only request an immutable snapshot.
- **UI thread isolation.** Slint types stay on the main thread. Background tasks only hold a `slint::Weak<MainWindow>` plus `Arc<Mutex<UiState>>` and use `slint::invoke_from_event_loop` for every UI-thread action. The async pump itself never calls `present()` directly.
- **Bounded submission.** UI uses `mpsc::Sender::try_send` on a 64-slot queue. A full or stopped core returns `CoreError::Busy` / `Stopped`; the UI shows a local transport error without inventing state.
- **Typed await path.** Host code and tests use `CoreHandle::execute(...)`, which sends via the same queue, awaits a one-shot reply and returns a `Result<CommandOutcome, CoreError>`.
- **Synchronous work in the actor.** Phase 1 config/DB operations are small and run inside the serial actor. Any future long-running I/O must move to Tokio's blocking pool and return through commands/events; the actor should not block on media work.
- **Shutdown tasks.** The event pump and OS-signal listener are runtime tasks. `CoreHost::shutdown` joins the actor, shuts down the runtime with a 2 s timeout, then drops the logging guard to flush.

## 4. Bootstrap sequence

`CoreHost::bootstrap(CoreOptions)` creates the Tokio runtime and runs `bootstrap::bootstrap`:

1. Resolve directories from the platform adapter (`config`, `data`, `cache`, `logs`) and create them.
2. If enabled, initialize `tracing` with a filter (`LIVE_PSALM_LOG` or explicit; default `info`), a daily rolling JSONL file layer and a compact stderr layer.
3. Log `starting Live Psalm` with app version/OS/architecture.
4. Register subsystems in order and initialize each, logging its result:
   - `platform` — identity, architecture, directories.
   - `logging` — file or host-provided subscriber.
   - `configuration` — load, migrate/recover, and persist defaults if needed.
   - `storage` — open DB, run migrations, record previous session, open active session.
5. Build immutable `AppInfo` and `AppState`; transition `Initializing → Ready` (revision 1) and publish `LifecycleChanged` with no correlation id.
6. Create the `EventBus` (512 live entries + 512 history entries), command dispatcher (five handlers) and bounded channel, then start the actor.

The UI subscribes with `subscribe_events()` after bootstrap. The subscription atomically returns a broadcast receiver and a clone of history, so startup events are available for the Diagnostics view without a race. Commands cannot be submitted by the UI before the event pump is attached because callbacks are installed in the same UI-thread sequence.

Startup failure after logging is installed is written to the log before the guard is flushed and the error is returned. Missing/invalid directories, invalid log filters, future-version config, corrupt config that cannot be backed up, DB/migration failures all fail startup with a typed error; they never pretend success.

## 5. Lifecycle, state and commands

### Lifecycle state machine

```
Initializing ──mark_ready──► Ready ──Shutdown────► ShuttingDown ──► Stopped
```

Transitions outside this path return `StateError::InvalidTransition`. Every transition increments `revision`. State revisions order events and make duplicate/stale delivery harmless in the UI.

### Commands

| Command | Payload | Handler behaviour | Success outcome | Confirmed event(s) |
| --- | --- | --- | --- | --- |
| `SetTheme` | `theme` | No-op if unchanged; validate config, atomic save, apply state | `ThemeSet { theme }` | `SettingsChanged` |
| `Navigate` | `section` | Same persistence/validation path | `Navigated { section }` | `SettingsChanged` |
| `SetWindowSize` | `width`, `height` | Clamp to config limits, save if changed | `WindowSizeSet { width, height }` (clamped) | `SettingsChanged` |
| `RequestSnapshot` | — | No mutation; emit current snapshot | `Snapshot(Box<AppSnapshot>)` | `StateResynced { snapshot }` |
| `Shutdown` (host-only) | — | Ready→ShuttingDown, close SQLite session, ShuttingDown→Stopped, continue even if session close fails | `ShutdownComplete { session_closed }` | `LifecycleChanged` ×2, optional error `Notice` |

Command envelopes contain a correlation id, source (`ui`, `host`, `api`) and command. Commands are serialised and idempotent when the requested value already matches state (no write/event). Handler failures are typed (`invalid_state`, `persistence`, `storage`, `invalid_command`, `internal`) and are turned by the actor into `CommandFailed { command, error }` with the same correlation id plus a warn log. Failed settings commands do not emit `SettingsChanged`.

### Events

`AppEvent` variants:

- `LifecycleChanged { previous, current, revision }`
- `SettingsChanged { settings, changed: [SettingKey], revision }`
- `StateResynced { snapshot }`
- `CommandFailed { command, error: FailureInfo }`
- `Notice { level, code, message }`

Each `EventEnvelope` carries a monotonic `sequence`, UTC timestamp, optional correlation id and the event. `EventBus::emit` retains history even with no receivers. A slow subscriber gets `RecvError::Lagged` instead of unbounded buffering; the app's UI event pump handles that by submitting `RequestSnapshot` and logging the resync. The bus does not block producers on consumers.

### State and snapshots

`AppState` holds lifecycle, revision, the validated `AppConfig`, boot info (app/version/platform/config/storage/log/session) and subsystem states. `AppSnapshot` is the complete serialisable read model: lifecycle, revision, settings (`theme`, `active_section`, window geometry), config summary/source, platform summary, storage summary (schema, path, previous session, session count), active session, log directory, subsystems and boot warnings. UI code only receives this snapshot and events.

## 6. Slint architecture

```
crates/ui/ui/
├── main.slint                  # window shell, root properties, callbacks
├── theme.slint                 # neutral graphite dark/light palette, state colours
├── types.slint                 # Page, ThemeChoice, SubsystemRow, ActivityRow
├── components/                 # reusable primitives
│   ├── sidebar.slint           # navigation + core status + version footer
│   ├── top-bar.slint           # page title/subtitle + status pill
│   ├── nav-item.slint
│   ├── brand-mark.slint
│   ├── banner.slint
│   ├── card.slint
│   ├── stat-card.slint
│   ├── info-row.slint
│   ├── activity-row.slint
│   └── theme-option.slint
└── views/
    ├── overview.slint          # real subsystem/runtime facts
    ├── diagnostics.slint       # live activity feed + paths
    └── settings.slint          # working theme setting + persisted facts
```

- **Visual language:** neutral graphite surfaces, one light-ink emphasis, hairline borders, state-only colour (success/warning/error/info), calm typography and density, no gradients, glows, glass, or decorative icons. Dark is the default and the primary design target; Light is a tested alternative theme via palette tokens. Theme changes are drawn only after the core's `SettingsChanged` event, not on click.
- **Components:** reusable Slint components own visual primitives; views compose them. No single large `.slint` file.
- **UI projection:** `UiState::new(snapshot, history)` builds the initial activity list; `UiState::apply` folds events, ignores state-bearing events older than the current snapshot revision, bounds activity to 100 rows, and clears an error banner after the next confirmed settings change. It keeps no domain change authority.
- **Navigation:** clicking a nav item submits `Navigate`; page content changes when the core event returns. The selected section is persisted. All UI-originating state operations go through the command architecture. Presentation-only transient UI feedback exists solely for command-transport failures (e.g. a full queue).
- **Durable window geometry:** initial size comes from config. After `ui.run()` returns, the binary reads logical size (physical size / scale factor), then `CoreHost::shutdown_with_window_size` sends `SetWindowSize` before `Shutdown`. A persistence failure there is logged and emitted but cannot prevent session closure.
- **Native window and dialogs:** Slint owns native window creation, title, decoration, geometry and rendering. Phase 1 has no modal native file dialogs because no feature needs one. `platform::WindowManager` defines the future multi-window contract; the Slint UI layer is the intended implementer because Slint owns the window and UI-thread affinity.
- **No web content:** no HTML/CSS/JS assets, no URL loading, no WebView, no browser APIs, no HTTP bridge. `scripts/check-no-browser-deps.sh` enforces direct manifests/resolved packages/frontend files/socket APIs.

## 7. Configuration

`config.toml` lives in the platform config directory. Current schema:

```toml
config_version = 1

[appearance]
theme = "dark"        # or "light"

[navigation]
active_section = "overview"  # overview | diagnostics | settings

[window]
width = 960          # clamped 960..=7680
height = 4320        # clamped 640..=4320
```

Loading pipeline (`ConfigStore::load`):

- Missing file → validated defaults, source `defaults` (bootstrap writes them).
- Root parse or validation failure → original moved to a unique `config.toml.<tag>.<UTC timestamp>.bak`; defaults returned with a warning, source `recovered`; original is preserved, never overwritten.
- No `config_version` → version 0; migration stamps version 1. The previous file is copied to a `.v1.<timestamp>.bak`, then the migrated file is atomically rewritten; source `migrated`; warning is surfaced.
- Version 1 valid → source `file`.
- Version greater than supported → hard `UnsupportedVersion`; file untouched and startup stops.
- Unknown fields are rejected by `deny_unknown_fields`; they trigger the safe recovery path instead of being silently dropped.
- Writes validate, serialise, create a unique temp file in the same directory, `sync_all`, rename over the destination, then sync the parent directory on Unix. On failure the temp file is removed and the previous file remains. Source `recovered`/`defaults` files are rewritten by bootstrap.

Config changes (`SetTheme`, `Navigate`, `SetWindowSize`) save before applying state and publishing. Loaded source/backup paths stay in the boot snapshot for Diagnostics.

## 8. SQLite storage

- `rusqlite` with bundled SQLite; database at `<data>/live-psalm.db`; backups at `<data>/backups/`; WAL journal mode, foreign keys ON, 5 s busy timeout, `synchronous=NORMAL`.
- Migration list is compiled, contiguous and checked (version, non-empty name/SQL). Each applied row in `schema_migrations` records version, name, SHA-256 of SQL, and UTC timestamp. On open, every applied record must match a compiled migration and checksum; a newer schema version or changed historical SQL fails closed.
- Pending migrations run one immediate transaction each. Applied migrations remain if a later one fails; the failed transaction rolls back. Before pending migrations on an existing DB (previous version > 0), `VACUUM INTO` writes a unique backup; fresh DBs need no backup.
- Schema v1 (`0001_foundation.sql`): `app_sessions(id, started_at, ended_at, app_version, platform, CHECK(ended_at IS NULL OR ended_at >= started_at))` with an index on `started_at`. This is a real dataset that proves lifecycle persistence and graceful shutdown, not a placeholder table for future product data.
- Timestamps are stored as UTC RFC3339 milliseconds and normalised before insert/return. Session ids are monotonic. `end_session` fails (`SessionNotActive`) for unknown/already-closed rows.
- The DB handle is `Mutex<Connection>`; actor operations are serial. Every open/migration/backup/session start/end is logged. Database path, schema version, previous session and count are shown in the UI via the snapshot.

## 9. Logging and diagnostics

- `tracing` spans and fields throughout; no unstructured `println!` for runtime events.
- `app-logging` resolves `LIVE_PSALM_LOG` or explicit override, default `info`; invalid filters are startup errors. It installs a compact stderr mirror and a daily rolling JSONL file (`live-psalm.jsonl.<date>`) under the log directory. `WorkerGuard` stays alive inside `CoreHost`; dropping it at shutdown flushes remaining records.
- Logged events include app startup, each subsystem registration/initialization, config loading/migration/recovery, DB open/migrations/backups/session lifecycle, command received/completed/failed with correlation id and source, event publication (debug sequence/name/revision), command/event outcomes, UI lifecycle events logged by the binary (window-loop errors, signal requests, smoke-test close, final geometry), shutdown and errors.
- Diagnostics view renders the in-process event stream (boot history + future), sequence/tone/title/detail/meta, bounded to 100 rows, plus log/database paths and activity count. No log parsing or network endpoint is used.

## 10. Platform layer

`PlatformAdapter` (Send + Sync) methods: `family`, `info`, `directories`, `capabilities`, `window_capabilities`, `displays`, `devices`, `notify`, `shutdown_source`.

| Capability | Phase 1 status | Implementation |
| --- | --- | --- |
| OS identification | Implemented | `os_info` + compile target family/architecture; adapters report distribution/version |
| Application directories | Implemented | Linux XDG defaults + `LIVE_PSALM_*` overrides; Windows `%APPDATA%`/`%LOCALAPPDATA%` + overrides; create recursively |
| Window management | Contract + Slint native window | `WindowManager`/`WindowCommand`/`WindowError` types; actual window is owned by Slint's native backend, UI supplies title/size and native decoration |
| Display enumeration | Interface only | Adapter returns `Unsupported`; planned for the native output phase (`DisplayInfo`) |
| Device enumeration | Interface only | Adapter returns `Unsupported`; planned for CPAL/media phase (`DeviceInfo`/`DeviceKind`) |
| System notifications | Interface only | Adapter returns `Unsupported`; planned with background-service events (`SystemNotification`) |
| Application lifecycle | Implemented | Tokio signal sources: Linux SIGINT/SIGTERM/SIGHUP; Windows Ctrl-C/Ctrl-Break/Console close/shutdown → binary quits the Slint event loop → graceful core shutdown |

Directories (Linux): `$XDG_CONFIG_HOME/live-psalm`, `$XDG_DATA_HOME/live-psalm`, `$XDG_CACHE_HOME/live-psalm`, `$XDG_STATE_HOME/live-psalm/logs` with `$HOME` fallbacks. Windows: `%APPDATA%\Live Psalm\config`, `%LOCALAPPDATA%\Live Psalm\{data,cache,logs}`. Overrides must be absolute; relative overrides are errors. Pure resolvers are unit-tested for both platforms with injected environments.

## 11. Graceful shutdown

Triggers: window close (Slint `run()` returns), an OS shutdown signal (listener calls `slint::quit_event_loop()`), or `--smoke-test` timer (same). The binary then:

1. Reads final logical window size.
2. Calls `CoreHost::shutdown_with_window_size` or `shutdown`.
3. Core sends `SetWindowSize` (best-effort; warning plus `CommandFailed` on error) then `Shutdown` through the same queue, after any queued commands.
4. `Shutdown` transitions to `ShuttingDown` (revision +1, event), closes the SQLite session row, attempts transition to `Stopped` (revision +1, event), and logs. If the session was already closed, it publishes an error `Notice`, returns `ShutdownComplete { session_closed: false }`, and still stops the app.
5. Actor replies, breaks its loop and drops the receiver. `CoreHost` joins it with a 2 s timeout, captures the final revision, shuts the runtime down with a 2 s timeout, removes pending UI/signal tasks, and drops the logging guard.
6. The binary returns success only if the UI loop ended without error and `session_closed` is true; otherwise it reports the failure and exits non-zero. The log is flushed before `CoreHost::shutdown` returns.

A panic or hard process kill cannot be made graceful by this path. A previous session whose `ended_at` is still NULL is surfaced as `Previous launch did not close cleanly` in Overview. The DB check constraint and session journal make interrupted runs visible rather than silent.

## 12. Testing and enforcement

- Unit tests: config versioning/recovery/atomic failures; state machine/diff/snapshot; event ordering/history/lag/no-receiver; logging filter/guard flush; migrations/checksums/backups/session CRUD; platform directory rules both OSes and adapter capability reporting; command handlers and failure isolation; UI model reducer and stub-free mapping helpers; CLI parsing; Slint navigation/theme conversion.
- Integration tests (`app-core`): bootstrap state/files/subsystems, correlated theme/navigation/geometry commands, typed snapshot outcome, restart persistence, failed persistence leaves state unchanged and publishes correlated `CommandFailed`, corrupt config quarantine, future config refusal, shutdown session closure.
- Native launch smoke: `xvfb-run` + real binary `--smoke-test` under `SLINT_BACKEND=winit-software`, isolated temp dirs, checks structured log records (startup, ready, smoke close, session end, stopped), config and DB artifacts, no ERROR logs.
- CI: `.github/workflows/ci.yml` runs native dependency guard, `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, build and Linux Xvfb smoke; a Windows job runs format, lint, tests and build.

## 13. Future boundaries (explicitly not implemented in Phase 1)

- **Media/graphics:** add `media`/`engine` crates later for wgpu rendering, capture, CPAL audio device I/O, FFmpeg supervision, NDI/OBS adapters. They receive commands and publish events through the same core; they do not mutate `AppState` directly.
- **Product domains:** add typed domain modules/crates for services, songs, Bible, presentation and scenes once their data model and persistence schema are designed. The existing SQLite migration runner is the intended path for those tables.
- **Outputs:** multi-window/display enumeration and a `WindowManager` implementation belong in the UI/native window layer; LAN clients are not part of the native-only baseline and would need an explicit, separately approved design.
- **Config:** bump `CONFIG_VERSION` and add a migration step for every schema change; never mutate a released migration step (checksum protection is for DB migrations, config tests cover version handling).
