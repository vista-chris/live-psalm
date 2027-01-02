# Live Psalms 2.0 — Phase 2 Persistence and Legacy Electron Import

**Date:** 2026-12-30  
**Status:** COMPLETE (schema v3 metadata/import journal, TOML config v3, safe read-only legacy importer, CLI workflow, tests and GUI verification)

---

## 1. Shell corrections from visual feedback

The bottom production area was aligned with the original Live Psalms layout:

- **Library:** removed the extra selected-song footer panel; song rows now use compact
  inline Add actions and the list extends to the bottom of the panel.
- **Service panel:** removed the large selected-item action panel. The footer is the
  original compact hint bar (`Click to preview · Enter to take live` / `↑↓ navigate`);
  per-item actions live in the row `⋯` menu. Row click previews the item through the
  native content command path.
- **Production bar:** uses the original structure and language:
  - Start/End stream button + vertical hairline + compact status pill (`Offline` /
    `Live · N`), background fill with translucent background token.
  - Centered `Transition` label with compact 28px select.
  - Timer: `↓/↑` direction button, monospaced `00:00`, 1m/5m/10m presets, running
    Pause/Stop, paused Resume/Reset, and an Options popover for count direction/reset.
  - Right: `Screen` label with `Black`, `Clear`, `Logo`, `Freeze` controls. Black/
    Clear use the real content Programme actions; Logo/Freeze report that they
    connect with the church-profile/emergency-overlay phase rather than pretending
    to be active.
- **Typography:** bundled Inter remains registered with GPUI; timer uses the installed
  DejaVu Sans Mono face with GPUI fallback when absent.

---

## 2. SQLite schema v3

Added `crates/storage/migrations/0003_metadata_and_legacy_import.sql`:

- **`app_metadata`** — versioned key/value JSON metadata (`legacy.*` settings,
  church profile, announcements, media/font indices, config hints).
- **`legacy_import_runs`** — importer version, read-only source root, content
  fingerprint, status (`running/completed/completed_with_warnings/failed`), options
  JSON, resume cursor, timestamps and final report JSON.
- **`legacy_import_items`** — per-run source item key, kind, source path, content
  hash, outcome (`imported/updated/skipped/unsupported/corrupt`), native target and
  warning/error message.

Storage API additions:

- `get_metadata`, `set_metadata`, `list_metadata`
- `begin_legacy_import` (resumes an existing `running` run for the same
  source/fingerprint/version)
- `record_legacy_import_item`, `update_legacy_import_cursor`,
  `finish_legacy_import`
- `legacy_import_run`, `latest_legacy_import_run`, `list_legacy_import_items`

Existing migration checksum/backup/future-schema protections remain intact; schema
upgrade from v1/v2 backs up the database first. Schema version is now **v3**.

---

## 3. TOML configuration v3

`app-config` now validates and persists non-secret sections in `config.toml`:

- `[scene]` — snap enabled/pixels, default transition, duration.
- `[broadcast]` — encoder profile, resolution, fps, bitrates, sample rate, keyframe
  interval, protocol, recording format/quality/directory, adaptive bitrate, and
  non-secret destination definitions.
- `[network]` — bind address, port, discovery flag, LED dimensions, client limit,
  rate limit, optional public URL/TLS-proxy flag.
- `[outputs]` — Audience/Stage resolution policy, LED dimensions, multiview columns,
  shared Programme feed preference.

Configuration version **2 → 3** migration inserts default sections, backs up the
previous file, rewrites atomically, and preserves older v0/v1 migration paths.
Validation rejects malformed IPs/ports/resolutions, invalid ranges and empty required
fields. Stream keys are **not** serialized into TOML; destinations only record a
`credential_configured` boolean. Recovered/unknown-field/future-version protections
remain unchanged.

---

## 4. Legacy Electron importer (`crates/legacy-import`)

A new library crate and CLI workflow:

```bash
broadcast-native --import-legacy <source-path> --dry-run [--json]
broadcast-native --import-legacy <source-path> [--json]
```

### Read-only source discovery

- Recursively discovers regular files (skips symlinks with a warning), computes a
  content-addressed source fingerprint and never writes inside the source tree.
- Reads exported `localStorage.json`/`local-storage/*.json` maps and direct
  `live_psalms_*.json` files.
- Reads Chromium/Electron `Local Storage/leveldb/*.log`, `*.ldb` and `*.sst` files
  directly using an in-crate read-only LevelDB reader (write batches, SSTable data
  blocks, Snappy decompression); no Electron/Node runtime is used.
- Supports media vault exports (`media-vault/manifest.json`, data URLs or
  `media-vault/files/*`) and copies Electron-uploaded files under `media/`.
  References are rewritten to copied native paths.
- Supports font vault exports (`font-vault/manifest.json` data URLs/files) and direct
  font files; copies fonts into native storage and records the font index.
- Imports `.worshipflow` service packages and native `live-psalm-project` v1 files.
- Detects raw Chromium IndexedDB structured-clone storage and reports it explicitly
  as unsupported (exported media/font vault manifests/files are imported directly);
  Electron data is never modified or deleted.

### Conversion and preservation

- Legacy songs → native `content::Song` with deterministic IDs, sections,
  arrangements and timestamps.
- Legacy themes + presentation-editor embedded themes → native `content::Theme`.
- Presentation-editor documents → native `Presentation` with text/image/video
  objects, geometry, styling, transitions, notes and backgrounds. Shapes that the
  current native model cannot represent are skipped with explicit warnings.
- Banded playlist/song/Bible slides and `.worshipflow` playlists → native
  presentations + services/items with deterministic IDs.
- Native `live-psalm-project` documents merge through the native project schema.
- Legacy settings/church profile/announcements/audio monitor/background/broadcast
  studio/remaining local-storage values are preserved under `legacy.*` metadata.
- **Secret handling:** `live_psalms_stream_keys_v1` is never copied into TOML/SQLite
  or logs; broadcast-studio secret fields are recursively replaced with `[redacted]`.
  Reports contain only redacted/actionable warnings.
- Non-secret legacy setting hints (UI theme, network port, default transition/
  duration, church name) are returned in the report and applied to native
  `config.toml` by the CLI when valid.

### Dry-run, resume, idempotency

- **Dry run:** performs all discovery/conversion and predicts
  imported/updated/skipped/unsupported/corrupt counts without writing content,
  metadata, files or journal rows.
- **Journaled run:** every item records outcome/content hash in
  `legacy_import_items`; resume cursor advances after each item.
- **Resume:** an interrupted `running` run for the same source fingerprint is reused
  and journaled items are reported again without reapplying writes.
- **Idempotency:** unchanged re-runs skip existing identical content/metadata/files;
  changed legacy items update the same deterministic native IDs without duplicating
  records. Conversion timestamps are deterministic so re-serialization is stable.
- **Corrupt/unsupported isolation:** malformed JSON/projects, unsupported shapes,
  remote/missing media, custom Bible metadata and raw IndexedDB are reported per item
  while valid items continue.

---

## 5. Verification

### Automated tests

- `cargo test --offline --workspace`: **266 passed, 0 failed, 0 ignored**.
  - storage 12 tests (including schema v3 migration/backup, metadata round-trip and
    resumable journal tests)
  - app-config 13 tests (v2→v3 migration, round-trip, validation, no stream-key
    serialization)
  - legacy-import 6 tests: LevelDB log/Snappy unit tests + integration tests for
    dry-run, corrupt/unsupported reporting, secret redaction, media/font copy,
    native `ContentWorkspace` load, resume/journal, idempotency, changed-source update
    and byte-for-byte source preservation
  - all prior content/render/platform/core/broadcast/media/network/app suites pass.

### CLI end-to-end verification

Executed on a fixture profile containing localStorage saved data, presentation/studio
JSON, media file, font vault data URL, `.worshipflow`, corrupt project, remote media,
custom Bible metadata, broadcast stream key, and `live_psalms_stream_keys_v1`:

1. **Dry run:** `13 imported, 0 updated, 0 skipped, 1 unsupported, 1 corrupt
   (total 15)`; no DB content/metadata/run rows or media/font directories created;
   source fingerprint recorded; source tree unchanged.
2. **Real run:** same counts, journal run #1, corrupt/unsupported items listed; config
   hints applied: `appearance.theme = light`, `network.port = 8097`,
   `scene.default_transition_ms = 325`; `config.toml` written as `config_version = 3`
   with `[scene]/[broadcast]/[network]/[outputs]`; media and font copied.
3. **Second run:** `0 imported, 0 updated, 13 skipped` (run #2), no duplicates;
   source tree hash unchanged.
4. **Secret scan:** `CLI_SECRET_STREAM_KEY_999` / `CLI_SECRET_KEY_888` absent from
   config, logs and native media; redaction reported.
5. **GUI launch on imported profile:** app opened with schema v3 / config v3, loaded
   `1 presentations · 1 songs · 1 services`, displayed the imported
   “Imported Legacy Song” in the Songs library, rendered its native slide in
   Preview/navigator, and listed the imported service item in the Service panel.

### Verification limits / deferrals

- Raw Chromium IndexedDB structured-clone decoding (browser V8 serializer) is not
  implemented; imported vault manifests/files are supported and raw IndexedDB is
  explicitly reported, never modified.
- Legacy custom Bible packages are preserved in metadata for the manifest/licensing
  Bible phase rather than activated silently.
- Imported broadcast destination encryption/credential vault entry is intentionally
  deferred to the secure credential/settings UI phase; legacy keys are never copied
  to plaintext config and must be re-entered.
- Legacy presentation models with shapes are imported with supported text/image/video
  objects preserved and skipped shapes reported; full shape support belongs to the
  editor/model parity phase.
- Windows legacy profile discovery/runtime verification remains scheduled with the
  Windows platform phases; path handling in the importer is platform-neutral.

---

## 6. Next phase (Phase 3) entry criteria

Phase 3 can now build GPUI worship/library workflows on top of the durable schema v3
and config v3 foundations:

1. Complete Songs editor/live preview, Bible manifest/licensing packaging and custom
   translation activation, presentation library/editor, Slide Settings sheet and
   themes management in GPUI.
2. Complete service templates/scheduling/item editing and ticker/media/font/church
   profile/countdown/sermon/pager/pads/search/settings screens.
3. Surface legacy import (dry-run/report/apply) and imported metadata in the native
   UI; activate custom Bible/font/media metadata through their owning screens.
