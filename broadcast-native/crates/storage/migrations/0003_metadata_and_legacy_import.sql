-- Phase 2 metadata, legacy Electron import journal and resumable/idempotent
-- import bookkeeping. Application metadata is versioned JSON keyed by name;
-- legacy import runs/items record every attempted source item and outcome.
CREATE TABLE app_metadata (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE legacy_import_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    importer_version INTEGER NOT NULL CHECK (importer_version >= 1),
    source_root TEXT NOT NULL,
    source_fingerprint TEXT NOT NULL,
    status TEXT NOT NULL CHECK (
        status IN ('running', 'completed', 'completed_with_warnings', 'failed')
    ),
    options_json TEXT NOT NULL,
    resume_cursor TEXT,
    started_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT,
    report_json TEXT
);

CREATE INDEX idx_legacy_import_runs_source
    ON legacy_import_runs (source_root, source_fingerprint, importer_version, status);

CREATE TABLE legacy_import_items (
    run_id INTEGER NOT NULL REFERENCES legacy_import_runs(id) ON DELETE CASCADE,
    item_key TEXT NOT NULL,
    kind TEXT NOT NULL,
    source_path TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK (
        outcome IN ('imported', 'updated', 'skipped', 'unsupported', 'corrupt')
    ),
    target_kind TEXT,
    target_id TEXT,
    message TEXT,
    recorded_at TEXT NOT NULL,
    PRIMARY KEY (run_id, item_key)
) WITHOUT ROWID;
