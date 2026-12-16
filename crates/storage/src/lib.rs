//! SQLite persistence and schema migrations.
//!
//! Phase 1 owns one small, real dataset: the application session journal.
//! Schema changes go through an ordered migration list; every applied migration
//! is checksummed, and an existing database is backed up with `VACUUM INTO`
//! before pending migrations run. A database from a newer build is refused
//! rather than modified.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// A schema migration applied by the migration runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    /// Positive, contiguous schema version.
    pub version: i64,
    /// Stable human-readable name.
    pub name: &'static str,
    /// SQL executed inside one immediate transaction.
    pub sql: &'static str,
}

/// Migrations owned by the Phase 1 foundation.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "foundation_sessions",
        sql: include_str!("../migrations/0001_foundation.sql"),
    },
    Migration {
        version: 2,
        name: "content_documents",
        sql: include_str!("../migrations/0002_content.sql"),
    },
];

/// Outcome of opening a database and running pending migrations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    /// Schema version found before this open.
    pub previous_version: i64,
    /// Schema version after this open.
    pub schema_version: i64,
    /// Migration versions applied during this open, in order.
    pub applied: Vec<i64>,
    /// Backup taken before applying pending migrations to an existing database.
    pub backup_path: Option<PathBuf>,
}

/// A row in `app_sessions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    /// Row identifier.
    pub id: i64,
    /// Session start.
    pub started_at: DateTime<Utc>,
    /// Session end, or `None` while active.
    pub ended_at: Option<DateTime<Utc>>,
    /// Application version that opened the session.
    pub app_version: String,
    /// Platform descriptor supplied by the caller.
    pub platform: String,
}

/// A versioned content document independent of its domain type.
///
/// The content crate serializes presentations, songs, services, themes,
/// templates, Bible translations and workspace metadata into these rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDocument {
    /// Record kind, for example `presentation` or `song`.
    pub kind: String,
    /// Stable identifier within the kind.
    pub id: String,
    /// Schema version of the JSON payload.
    pub schema_version: i64,
    /// JSON payload.
    pub data: String,
    /// Update timestamp in RFC 3339 form.
    pub updated_at: String,
}

/// Storage failure.
#[derive(Debug, Error)]
pub enum StorageError {
    /// A directory needed by storage could not be created.
    #[error("storage directory {path} could not be created: {source}")]
    Directory {
        /// Directory that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// A SQLite operation failed.
    #[error("SQLite operation failed: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A migration list is malformed.
    #[error("invalid migration set: {0}")]
    InvalidMigrations(String),
    /// The database was written by a newer build.
    #[error(
        "database schema version {found} is newer than this build supports ({supported}); refusing to modify it"
    )]
    SchemaTooNew {
        /// Version found in `schema_migrations`.
        found: i64,
        /// Highest version known to this build.
        supported: i64,
    },
    /// Applied migrations and the compiled migration list disagree.
    #[error("database migration history is inconsistent: {0}")]
    MigrationHistory(String),
    /// An applied migration's SQL differs from the compiled migration.
    #[error("database migration {version} ({name}) checksum does not match the applied migration")]
    MigrationChecksum {
        /// Migration version.
        version: i64,
        /// Migration name.
        name: String,
    },
    /// A pre-migration backup could not be written.
    #[error("could not back up database to {path}: {source}")]
    Backup {
        /// Destination that was attempted.
        path: PathBuf,
        /// SQLite backup error.
        #[source]
        source: rusqlite::Error,
    },
    /// A stored value could not be decoded.
    #[error("invalid data stored in the database: {0}")]
    Data(String),
    /// An operation required an active session row that is not active.
    #[error("session {0} is not active")]
    SessionNotActive(i64),
    /// The connection mutex was poisoned by a panic in another thread.
    #[error("storage lock is poisoned")]
    LockPoisoned,
}

/// Thread-safe SQLite storage.
pub struct Storage {
    connection: Mutex<Connection>,
    path: PathBuf,
    schema_version: i64,
    migration_report: MigrationReport,
}

impl std::fmt::Debug for Storage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Storage")
            .field("path", &self.path)
            .field("schema_version", &self.schema_version)
            .finish_non_exhaustive()
    }
}

impl Storage {
    /// Open or create the database and apply every pending migration.
    ///
    /// `backup_dir` receives a `VACUUM INTO` copy before an existing database
    /// is upgraded.
    ///
    /// # Errors
    ///
    /// Returns a directory, SQLite, migration, checksum, backup or lock error.
    /// A failed migration leaves the previous schema intact.
    pub fn open(
        path: impl Into<PathBuf>,
        backup_dir: impl Into<PathBuf>,
    ) -> Result<Self, StorageError> {
        Self::open_with_migrations(path.into(), backup_dir.into(), MIGRATIONS)
    }

    fn open_with_migrations(
        path: PathBuf,
        backup_dir: PathBuf,
        migrations: &[Migration],
    ) -> Result<Self, StorageError> {
        validate_migrations(migrations)?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| StorageError::Directory {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let mut connection = Connection::open(&path)?;
        configure_connection(&connection)?;
        let report = migrate(&mut connection, &backup_dir, migrations)?;
        tracing::info!(
            path = %path.display(),
            schema_version = report.schema_version,
            applied = ?report.applied,
            backup = report.backup_path.as_ref().map(|value| value.display().to_string()),
            "storage opened"
        );

        Ok(Self {
            connection: Mutex::new(connection),
            path,
            schema_version: report.schema_version,
            migration_report: report,
        })
    }

    /// Current migrated schema version.
    #[must_use]
    pub const fn schema_version(&self) -> i64 {
        self.schema_version
    }

    /// Database file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Report produced when this handle opened the database.
    #[must_use]
    pub const fn migration_report(&self) -> &MigrationReport {
        &self.migration_report
    }

    /// Read every versioned content document, ordered deterministically.
    ///
    /// # Errors
    ///
    /// Returns a lock, SQLite or data validation error.
    pub fn list_content_documents(&self) -> Result<Vec<StoredDocument>, StorageError> {
        let connection = self.lock()?;
        let mut statement = connection.prepare(
            "SELECT kind, id, schema_version, data, updated_at
             FROM content_documents
             ORDER BY kind ASC, id ASC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(StoredDocument {
                kind: row.get(0)?,
                id: row.get(1)?,
                schema_version: row.get(2)?,
                data: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?;
        let mut documents = Vec::new();
        for row in rows {
            let document = row?;
            if document.kind.trim().is_empty()
                || document.id.trim().is_empty()
                || document.schema_version < 1
                || document.data.is_empty()
            {
                return Err(StorageError::Data(format!(
                    "invalid content document ({}, {})",
                    document.kind, document.id
                )));
            }
            documents.push(document);
        }
        Ok(documents)
    }

    /// Apply an incremental content batch in one transaction. Upserts and
    /// deletes either all commit or none do.
    ///
    /// # Errors
    ///
    /// Returns a lock, SQLite or data validation error.
    pub fn apply_content_changes(
        &self,
        upserts: &[StoredDocument],
        deletes: &[(String, String)],
    ) -> Result<(), StorageError> {
        for document in upserts {
            if document.kind.trim().is_empty()
                || document.id.trim().is_empty()
                || document.schema_version < 1
                || document.data.is_empty()
            {
                return Err(StorageError::Data(format!(
                    "invalid content document ({}, {})",
                    document.kind, document.id
                )));
            }
        }
        if upserts.is_empty() && deletes.is_empty() {
            return Ok(());
        }
        let mut connection = self.lock()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (kind, id) in deletes {
            transaction.execute(
                "DELETE FROM content_documents WHERE kind = ?1 AND id = ?2",
                params![kind, id],
            )?;
        }
        for document in upserts {
            transaction.execute(
                "INSERT INTO content_documents (kind, id, schema_version, data, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(kind, id) DO UPDATE SET
                     schema_version = excluded.schema_version,
                     data = excluded.data,
                     updated_at = excluded.updated_at",
                params![
                    document.kind,
                    document.id,
                    document.schema_version,
                    document.data,
                    document.updated_at
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Insert a new active session row.
    ///
    /// # Errors
    ///
    /// Returns a storage lock or SQLite error.
    pub fn begin_session(
        &self,
        app_version: &str,
        platform: &str,
    ) -> Result<SessionRecord, StorageError> {
        let connection = self.lock()?;
        let started_at = normalize_timestamp(Utc::now());
        connection.execute(
            "INSERT INTO app_sessions (started_at, app_version, platform) VALUES (?1, ?2, ?3)",
            params![format_timestamp(started_at), app_version, platform],
        )?;
        let id = connection.last_insert_rowid();
        tracing::info!(
            session_id = id,
            started_at = %started_at.to_rfc3339(),
            app_version,
            platform,
            "application session started"
        );
        Ok(SessionRecord {
            id,
            started_at,
            ended_at: None,
            app_version: app_version.to_owned(),
            platform: platform.to_owned(),
        })
    }

    /// Mark an active session as ended.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::SessionNotActive`] when the row does not exist or
    /// was already closed, or a lock/SQLite error.
    pub fn end_session(
        &self,
        session_id: i64,
        ended_at: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let connection = self.lock()?;
        let updated = connection.execute(
            "UPDATE app_sessions SET ended_at = ?1 WHERE id = ?2 AND ended_at IS NULL",
            params![format_timestamp(ended_at), session_id],
        )?;
        if updated == 0 {
            return Err(StorageError::SessionNotActive(session_id));
        }
        tracing::info!(
            session_id,
            ended_at = %ended_at.to_rfc3339(),
            "application session ended"
        );
        Ok(())
    }

    /// Most recent session row, active or completed.
    ///
    /// # Errors
    ///
    /// Returns a lock, SQLite, or stored-data decoding error.
    pub fn latest_session(&self) -> Result<Option<SessionRecord>, StorageError> {
        let connection = self.lock()?;
        let row = connection
            .query_row(
                "SELECT id, started_at, ended_at, app_version, platform \
                 FROM app_sessions ORDER BY id DESC LIMIT 1",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(id, started_at, ended_at, app_version, platform)| {
            Ok(SessionRecord {
                id,
                started_at: parse_timestamp(&started_at)?,
                ended_at: ended_at.as_deref().map(parse_timestamp).transpose()?,
                app_version,
                platform,
            })
        })
        .transpose()
    }

    /// Number of sessions recorded in the database.
    ///
    /// # Errors
    ///
    /// Returns a lock or SQLite error.
    pub fn session_count(&self) -> Result<u64, StorageError> {
        let connection = self.lock()?;
        let count: i64 =
            connection.query_row("SELECT COUNT(*) FROM app_sessions", [], |row| row.get(0))?;
        u64::try_from(count)
            .map_err(|_| StorageError::Data(format!("negative session count {count}")))
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>, StorageError> {
        self.connection
            .lock()
            .map_err(|_| StorageError::LockPoisoned)
    }
}

fn configure_connection(connection: &Connection) -> Result<(), StorageError> {
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    let journal_mode: String =
        connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        tracing::warn!(
            journal_mode,
            "SQLite accepted a journal mode other than WAL for this database file"
        );
    }
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(())
}

fn validate_migrations(migrations: &[Migration]) -> Result<(), StorageError> {
    if migrations.is_empty() {
        return Err(StorageError::InvalidMigrations(
            "at least one migration is required".to_owned(),
        ));
    }
    for (index, migration) in migrations.iter().enumerate() {
        let expected = i64::try_from(index + 1)
            .map_err(|_| StorageError::InvalidMigrations("too many migrations".to_owned()))?;
        if migration.version != expected {
            return Err(StorageError::InvalidMigrations(format!(
                "migration at index {index} has version {}, expected {expected}",
                migration.version
            )));
        }
        if migration.name.trim().is_empty() {
            return Err(StorageError::InvalidMigrations(format!(
                "migration {expected} has an empty name"
            )));
        }
        if migration.sql.trim().is_empty() {
            return Err(StorageError::InvalidMigrations(format!(
                "migration {expected} has empty SQL"
            )));
        }
    }
    Ok(())
}

struct AppliedMigration {
    version: i64,
    name: String,
    checksum: String,
}

fn migrate(
    connection: &mut Connection,
    backup_dir: &Path,
    migrations: &[Migration],
) -> Result<MigrationReport, StorageError> {
    let supported = migrations.last().map_or(0, |migration| migration.version);
    let table_exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations')",
        [],
        |row| row.get(0),
    )?;

    let mut applied = Vec::new();
    if table_exists {
        let mut statement = connection
            .prepare("SELECT version, name, checksum FROM schema_migrations ORDER BY version")?;
        let rows = statement.query_map([], |row| {
            Ok(AppliedMigration {
                version: row.get(0)?,
                name: row.get(1)?,
                checksum: row.get(2)?,
            })
        })?;
        for row in rows {
            applied.push(row?);
        }
    }

    let mut applied_versions = Vec::with_capacity(applied.len());
    for record in &applied {
        let Some(migration) = migrations
            .iter()
            .find(|migration| migration.version == record.version)
        else {
            if record.version > supported {
                return Err(StorageError::SchemaTooNew {
                    found: record.version,
                    supported,
                });
            }
            return Err(StorageError::MigrationHistory(format!(
                "migration version {} ({}) is recorded but not present in this build",
                record.version, record.name
            )));
        };
        if record.name != migration.name || record.checksum != migration_checksum(migration.sql) {
            return Err(StorageError::MigrationChecksum {
                version: migration.version,
                name: migration.name.to_owned(),
            });
        }
        applied_versions.push(record.version);
    }

    for (index, migration) in migrations.iter().enumerate() {
        if index < applied_versions.len() && applied_versions[index] != migration.version {
            return Err(StorageError::MigrationHistory(format!(
                "expected an applied migration for version {}, found {:?}",
                migration.version,
                applied_versions.get(index)
            )));
        }
    }

    let previous_version = applied_versions.last().copied().unwrap_or(0);
    let pending: Vec<&Migration> = migrations
        .iter()
        .filter(|migration| migration.version > previous_version)
        .collect();

    let mut backup_path = None;
    if !pending.is_empty() && previous_version > 0 {
        let backup = backup_database(connection, backup_dir, previous_version)?;
        tracing::info!(
            path = %backup.display(),
            previous_version,
            "database backed up before applying migrations"
        );
        backup_path = Some(backup);
    }

    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
             version INTEGER PRIMARY KEY NOT NULL,
             name TEXT NOT NULL,
             checksum TEXT NOT NULL,
             applied_at TEXT NOT NULL
         ) WITHOUT ROWID;",
    )?;

    let mut newly_applied = Vec::with_capacity(pending.len());
    for migration in pending {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(migration.sql)?;
        transaction.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?1, ?2, ?3, ?4)",
            params![
                migration.version,
                migration.name,
                migration_checksum(migration.sql),
                format_timestamp(Utc::now())
            ],
        )?;
        transaction.commit()?;
        tracing::info!(
            version = migration.version,
            name = migration.name,
            "database migration applied"
        );
        newly_applied.push(migration.version);
    }

    Ok(MigrationReport {
        previous_version,
        schema_version: supported,
        applied: newly_applied,
        backup_path,
    })
}

fn backup_database(
    connection: &Connection,
    backup_dir: &Path,
    previous_version: i64,
) -> Result<PathBuf, StorageError> {
    fs::create_dir_all(backup_dir).map_err(|source| StorageError::Directory {
        path: backup_dir.to_path_buf(),
        source,
    })?;
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut attempt = 0_u32;
    let backup_path = loop {
        let suffix = if attempt == 0 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let candidate = backup_dir.join(format!(
            "live-psalm-schema-v{previous_version}-{stamp}{suffix}.db"
        ));
        if !candidate.exists() {
            break candidate;
        }
        attempt = attempt.saturating_add(1);
    };
    let backup_text = backup_path
        .to_str()
        .ok_or_else(|| StorageError::Data("backup path is not valid UTF-8".to_owned()))?;
    connection
        .execute("VACUUM INTO ?1", params![backup_text])
        .map_err(|source| StorageError::Backup {
            path: backup_path.clone(),
            source,
        })?;
    Ok(backup_path)
}

fn migration_checksum(sql: &str) -> String {
    let digest = Sha256::digest(sql.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn normalize_timestamp(timestamp: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(timestamp.timestamp_millis()).unwrap_or(timestamp)
}

fn format_timestamp(timestamp: DateTime<Utc>) -> String {
    timestamp.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parse_timestamp(value: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(value)
        .map(|timestamp| timestamp.with_timezone(&Utc))
        .map_err(|error| StorageError::Data(format!("timestamp {value:?}: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const THIRD_MIGRATION: Migration = Migration {
        version: 3,
        name: "test_notes",
        sql: "CREATE TABLE test_notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL);",
    };

    fn paths(directory: &tempfile::TempDir) -> (PathBuf, PathBuf) {
        (
            directory.path().join("data").join("live-psalm.db"),
            directory.path().join("data").join("backups"),
        )
    }

    #[test]
    fn fresh_database_runs_migrations_once_and_enables_pragmas() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let storage = Storage::open(&database, &backups).expect("open");
        assert_eq!(storage.schema_version(), 2);
        assert_eq!(storage.migration_report().previous_version, 0);
        assert_eq!(storage.migration_report().applied, vec![1, 2]);
        assert!(storage.migration_report().backup_path.is_none());
        assert!(database.exists());

        {
            let connection = storage.lock().expect("connection");
            let foreign_keys: i64 = connection
                .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
                .expect("pragma");
            assert_eq!(foreign_keys, 1);
            let migrations: i64 = connection
                .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                    row.get(0)
                })
                .expect("count");
            assert_eq!(migrations, 2);
        }
        drop(storage);

        let reopened = Storage::open(&database, &backups).expect("reopen");
        assert_eq!(reopened.migration_report().applied, Vec::<i64>::new());
        assert_eq!(reopened.migration_report().previous_version, 2);
        assert!(reopened.migration_report().backup_path.is_none());
    }

    #[test]
    fn sessions_begin_end_and_survive_reopen() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let storage = Storage::open(&database, &backups).expect("open");
        assert_eq!(storage.latest_session().expect("latest"), None);

        let session = storage
            .begin_session("0.1.0", "Linux x86_64")
            .expect("begin session");
        assert_eq!(session.ended_at, None);
        assert_eq!(storage.session_count().expect("count"), 1);
        let latest = storage.latest_session().expect("latest").expect("row");
        assert_eq!(latest.id, session.id);
        assert_eq!(latest.started_at, session.started_at);

        let ended_at = session.started_at + chrono::Duration::seconds(3);
        storage
            .end_session(session.id, ended_at)
            .expect("end session");
        drop(storage);

        let reopened = Storage::open(&database, &backups).expect("reopen");
        let latest = reopened.latest_session().expect("latest").expect("row");
        assert_eq!(latest.id, session.id);
        assert_eq!(latest.ended_at, Some(ended_at));
        assert_eq!(latest.app_version, "0.1.0");
        assert_eq!(latest.platform, "Linux x86_64");
    }

    #[test]
    fn ending_an_unknown_or_closed_session_is_an_error() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let storage = Storage::open(&database, &backups).expect("open");
        let now = Utc::now();

        assert!(matches!(
            storage.end_session(42, now),
            Err(StorageError::SessionNotActive(42))
        ));
        let session = storage.begin_session("0.1.0", "test").expect("begin");
        let ended_at = session.started_at + chrono::Duration::seconds(1);
        storage
            .end_session(session.id, ended_at)
            .expect("first end");
        assert!(matches!(
            storage.end_session(session.id, ended_at),
            Err(StorageError::SessionNotActive(id)) if id == session.id
        ));
    }

    #[test]
    fn upgrade_applies_pending_migrations_and_backs_up_existing_database() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let version_one = [MIGRATIONS[0]];
        let storage =
            Storage::open_with_migrations(database.clone(), backups.clone(), &version_one)
                .expect("version 1 database");
        let session = storage.begin_session("0.1.0", "test").expect("session");
        storage.end_session(session.id, Utc::now()).expect("end");
        drop(storage);

        let upgraded = Storage::open_with_migrations(database.clone(), backups.clone(), MIGRATIONS)
            .expect("upgrade");

        assert_eq!(upgraded.schema_version(), 2);
        assert_eq!(upgraded.migration_report().previous_version, 1);
        assert_eq!(upgraded.migration_report().applied, vec![2]);
        let backup = upgraded
            .migration_report()
            .backup_path
            .clone()
            .expect("migration backup");
        assert!(backup.exists());
        assert_eq!(backup.parent(), Some(backups.as_path()));

        let backup_connection = Connection::open(&backup).expect("open backup");
        let backup_version: i64 = backup_connection
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .expect("backup version");
        assert_eq!(backup_version, 1);
        let table_exists: bool = backup_connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'content_documents')",
                [],
                |row| row.get(0),
            )
            .expect("table check");
        assert!(!table_exists);
        let session_count: i64 = backup_connection
            .query_row("SELECT COUNT(*) FROM app_sessions", [], |row| row.get(0))
            .expect("session count");
        assert_eq!(session_count, 1);

        {
            let connection = upgraded.lock().expect("connection");
            let new_table_exists: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'content_documents')",
                    [],
                    |row| row.get(0),
                )
                .expect("table check");
            assert!(new_table_exists);
        }
    }

    #[test]
    fn newer_schema_is_refused_without_modification() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let upgrade_migrations = [MIGRATIONS[0], MIGRATIONS[1], THIRD_MIGRATION];
        let upgraded =
            Storage::open_with_migrations(database.clone(), backups.clone(), &upgrade_migrations)
                .expect("newer database");
        drop(upgraded);

        let error = Storage::open_with_migrations(database.clone(), backups.clone(), MIGRATIONS)
            .expect_err("newer database must be refused");

        assert!(matches!(
            error,
            StorageError::SchemaTooNew {
                found: 3,
                supported: 2
            }
        ));
        let connection = Connection::open(&database).expect("open raw");
        let version: i64 = connection
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .expect("version");
        assert_eq!(version, 3);
    }

    #[test]
    fn changed_migration_sql_is_detected_by_checksum() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let storage = Storage::open(&database, &backups).expect("open");
        drop(storage);

        let tampered = [Migration {
            version: 1,
            name: MIGRATIONS[0].name,
            sql: "CREATE TABLE app_sessions (id INTEGER PRIMARY KEY);",
        }];
        let error = Storage::open_with_migrations(database, backups, &tampered)
            .expect_err("checksum mismatch must fail");

        assert!(matches!(
            error,
            StorageError::MigrationChecksum { version: 1, .. }
        ));
    }

    #[test]
    fn invalid_migration_lists_are_rejected() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let gap = [
            Migration {
                version: 1,
                name: "one",
                sql: "SELECT 1;",
            },
            Migration {
                version: 3,
                name: "three",
                sql: "SELECT 3;",
            },
        ];
        let error = Storage::open_with_migrations(database, backups, &gap)
            .expect_err("gapped migration list");
        assert!(matches!(error, StorageError::InvalidMigrations(_)));
    }

    #[test]
    fn failed_fresh_migration_rolls_back_its_transaction() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let broken = [Migration {
            version: 1,
            name: "broken",
            sql: "CREATE TABLE ok (id INTEGER PRIMARY KEY); THIS IS NOT SQL;",
        }];

        let error = Storage::open_with_migrations(database.clone(), backups.clone(), &broken)
            .expect_err("broken migration must fail");
        assert!(matches!(error, StorageError::Sqlite(_)));

        let connection = Connection::open(&database).expect("open raw");
        let table_exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'ok')",
                [],
                |row| row.get(0),
            )
            .expect("table check");
        assert!(!table_exists, "failed migration must roll back");
        let applied: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
                [],
                |row| row.get(0),
            )
            .expect("migration table");
        assert_eq!(applied, 1);
        let records: i64 = connection
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .expect("records");
        assert_eq!(records, 0);
    }

    #[test]
    fn content_documents_round_trip_and_incremental_delete() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let storage = Storage::open(&database, &backups).expect("open");
        let upserts = vec![
            StoredDocument {
                kind: "presentation".to_owned(),
                id: "pres-1".to_owned(),
                schema_version: 1,
                data: "{\"title\":\"One\"}".to_owned(),
                updated_at: "2026-01-01T00:00:00.000Z".to_owned(),
            },
            StoredDocument {
                kind: "song".to_owned(),
                id: "song-1".to_owned(),
                schema_version: 1,
                data: "{\"title\":\"Grace\"}".to_owned(),
                updated_at: "2026-01-01T00:00:00.000Z".to_owned(),
            },
        ];
        storage
            .apply_content_changes(&upserts, &[])
            .expect("insert");
        let listed = storage.list_content_documents().expect("list");
        assert_eq!(listed, upserts);
        let replacement = vec![StoredDocument {
            data: "{\"title\":\"Updated\"}".to_owned(),
            ..upserts[0].clone()
        }];
        storage
            .apply_content_changes(&replacement, &[("song".to_owned(), "song-1".to_owned())])
            .expect("update");
        let listed = storage.list_content_documents().expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].data, "{\"title\":\"Updated\"}");
        // Invalid records are rejected before the transaction starts.
        let invalid = vec![StoredDocument {
            kind: String::new(),
            id: "x".to_owned(),
            schema_version: 1,
            data: "{}".to_owned(),
            updated_at: String::new(),
        }];
        assert!(matches!(
            storage.apply_content_changes(&invalid, &[]),
            Err(StorageError::Data(_))
        ));
        drop(storage);
        let reopened = Storage::open(&database, &backups).expect("reopen");
        assert_eq!(reopened.list_content_documents().expect("list").len(), 1);
    }

    #[test]
    fn empty_content_batch_is_a_no_op() {
        let directory = tempfile::tempdir().expect("temp directory");
        let (database, backups) = paths(&directory);
        let storage = Storage::open(&database, &backups).expect("open");
        storage.apply_content_changes(&[], &[]).expect("no-op");
        assert!(storage.list_content_documents().expect("list").is_empty());
    }
}
