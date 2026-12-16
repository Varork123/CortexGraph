pub mod cartridges;
pub mod importer;
pub mod queries;
pub mod schema;
pub mod snapshots;
pub mod templates;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use rusqlite::ffi::sqlite3_auto_extension;
use rusqlite::{params, Connection, ErrorCode, Transaction, TransactionBehavior};
use thiserror::Error;
use uuid::Uuid;

use crate::brain::embedder::LocalEmbedder;

static REGISTER_SQLITE_VEC: Once = Once::new();
const BUSY_TIMEOUT_MS: u64 = 8_000;
const TX_BUSY_MAX_RETRIES: usize = 4;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("failed to open brain database at {path}: {reason}")]
    OpenFailed { path: PathBuf, reason: String },
    #[error("schema migration failed: {0}")]
    MigrationFailed(String),
    #[error("database is temporarily locked by another agent or process ({0}); please retry in a moment")]
    Busy(String),
    #[error("query execution failed: {0}")]
    QueryFailed(String),
    #[error("snapshot operation failed: {0}")]
    SnapshotFailed(String),
    #[error("database mutex poisoned")]
    LockPoisoned,
    #[error("embedder error: {0}")]
    Embedder(#[from] crate::brain::embedder::EmbedderError),
}

pub(crate) fn map_sqlite_error(err: rusqlite::Error) -> DbError {
    match err {
        rusqlite::Error::SqliteFailure(sqlite_err, msg)
            if matches!(
                sqlite_err.code,
                ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked
            ) =>
        {
            DbError::Busy(msg.unwrap_or_else(|| sqlite_err.to_string()))
        }
        other => DbError::QueryFailed(other.to_string()),
    }
}

/// Thread-safe handle to a single `.brain` SQLite database (`sqlite-vec` + `FTS5`).
#[derive(Clone)]
pub struct BrainDatabase {
    path: PathBuf,
    conn: Arc<Mutex<Connection>>,
    embedder: LocalEmbedder,
}

impl std::fmt::Debug for BrainDatabase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrainDatabase")
            .field("path", &self.path)
            .finish()
    }
}

impl BrainDatabase {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DbError> {
        Self::open_internal(path, true)
    }

    /// Opens an imported `.brain` cartridge without overwriting an intentionally empty brain.
    pub fn open_cartridge(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let path_ref = path.as_ref();
        if !path_ref.exists() {
            return Err(DbError::OpenFailed {
                path: path_ref.to_path_buf(),
                reason: "cartridge file does not exist".to_string(),
            });
        }
        Self::open_internal(path_ref, false)
    }

    /// Creates a brand-new `.brain` cartridge (empty by default, or seeded when `seed_starter` is true).
    pub fn create_cartridge(
        path: impl AsRef<Path>,
        seed_starter: bool,
    ) -> Result<Self, DbError> {
        Self::open_internal(path, seed_starter)
    }

    /// Clears all nodes, synapses, vectors, FTS entries, revisions, and ROI counters
    /// from the currently active `.brain` database, optionally re-seeding starter nodes.
    pub fn reset(&self, seed_starter: bool) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            tx.execute_batch(
                r#"
                DELETE FROM node_revisions;
                DELETE FROM edges;
                DELETE FROM vec_nodes;
                DELETE FROM nodes;
                DELETE FROM fts_nodes;
                DELETE FROM meta;
                "#,
            )
            .map_err(map_sqlite_error)?;

            if !seed_starter {
                tx.execute_batch(
                    r#"
                    INSERT INTO meta (key, value) VALUES ('tokens_saved', '0');
                    INSERT INTO meta (key, value) VALUES ('recalls_count', '0');
                    "#,
                )
                .map_err(map_sqlite_error)?;
            }

            Ok(())
        })?;

        if seed_starter {
            queries::seed_if_empty(self)?;
        }
        Ok(())
    }

    fn open_internal(path: impl AsRef<Path>, seed_if_blank: bool) -> Result<Self, DbError> {
        register_sqlite_vec();
        let path_buf = path.as_ref().to_path_buf();
        if let Some(parent) = path_buf.parent() {
            std::fs::create_dir_all(parent).map_err(|err| DbError::OpenFailed {
                path: path_buf.clone(),
                reason: err.to_string(),
            })?;
        }

        let conn = Connection::open(&path_buf).map_err(|err| DbError::OpenFailed {
            path: path_buf.clone(),
            reason: err.to_string(),
        })?;

        Self::from_connection(path_buf, conn, seed_if_blank)
    }

    pub fn open_in_memory() -> Result<Self, DbError> {
        register_sqlite_vec();
        let conn = Connection::open_in_memory().map_err(|err| DbError::OpenFailed {
            path: PathBuf::from(":memory:"),
            reason: err.to_string(),
        })?;
        Self::from_connection(PathBuf::from(":memory:"), conn, true)
    }

    fn from_connection(
        path: PathBuf,
        conn: Connection,
        seed_if_blank: bool,
    ) -> Result<Self, DbError> {
        let _ = conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS));
        conn.execute_batch(schema::SCHEMA_SQL)
            .map_err(|err| DbError::MigrationFailed(err.to_string()))?;
        migrate_edges_relation_check(&conn)?;
        migrate_nodes_metadata_columns(&conn)?;

        let embedder = LocalEmbedder::new()?;
        let db = Self {
            path,
            conn: Arc::new(Mutex::new(conn)),
            embedder,
        };

        if seed_if_blank {
            queries::seed_if_empty(&db)?;
        }
        Ok(db)
    }

    /// Exports a compacted standalone `.brain` cartridge via SQLite `VACUUM INTO`
    /// using an adjacent temporary file and atomic replacement.
    pub fn export_cartridge(&self, target_path: impl AsRef<Path>) -> Result<(), DbError> {
        let target = target_path.as_ref();
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| DbError::QueryFailed(err.to_string()))?;
        }

        let temp_name = format!(
            ".{}.{}.tmp",
            target
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("cartridge.brain"),
            &Uuid::new_v4().to_string()[..8]
        );
        let temp_target = match target.parent() {
            Some(parent) => parent.join(temp_name),
            None => PathBuf::from(temp_name),
        };
        let _ = std::fs::remove_file(&temp_target);

        let temp_str = temp_target
            .to_str()
            .ok_or_else(|| DbError::QueryFailed("invalid UTF-8 cartridge path".to_string()))?;

        let vacuum_res = self.with_conn(|conn| {
            conn.execute("VACUUM INTO ?1", params![temp_str])
                .map_err(map_sqlite_error)?;
            Ok(())
        });

        if let Err(err) = vacuum_res {
            let _ = std::fs::remove_file(&temp_target);
            return Err(err);
        }

        replace_file_atomically(&temp_target, target)
            .map_err(|err| DbError::QueryFailed(format!("failed to finalize exported cartridge: {err}")))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn display_name(&self) -> String {
        self.path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("default.brain")
            .to_string()
    }

    pub fn embedder(&self) -> &LocalEmbedder {
        &self.embedder
    }

    pub fn with_conn<F, T>(&self, f: F) -> Result<T, DbError>
    where
        F: FnOnce(&mut Connection) -> Result<T, DbError>,
    {
        let mut guard = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        f(&mut guard)
    }

    /// Executes an immediate write transaction with bounded retry on `SQLITE_BUSY` / `SQLITE_LOCKED`.
    pub fn with_write_tx<F, T>(&self, mut f: F) -> Result<T, DbError>
    where
        F: FnMut(&Transaction<'_>) -> Result<T, DbError>,
    {
        let mut attempt = 0_usize;
        loop {
            let res = self.with_conn(|conn| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(map_sqlite_error)?;
                let out = f(&tx)?;
                tx.commit().map_err(map_sqlite_error)?;
                Ok(out)
            });

            match res {
                Ok(val) => return Ok(val),
                Err(DbError::Busy(_)) if attempt + 1 < TX_BUSY_MAX_RETRIES => {
                    attempt += 1;
                    let backoff_ms = 35 * (attempt as u64);
                    std::thread::sleep(Duration::from_millis(backoff_ms));
                }
                Err(err) => return Err(err),
            }
        }
    }
}

pub(crate) fn replace_file_atomically(temp_path: &Path, target_path: &Path) -> std::io::Result<()> {
    match std::fs::rename(temp_path, target_path) {
        Ok(()) => Ok(()),
        Err(rename_err) => {
            if target_path.exists() {
                std::fs::remove_file(target_path)?;
                std::fs::rename(temp_path, target_path)
            } else {
                Err(rename_err)
            }
        }
    }
}

pub(crate) fn atomic_write_string(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp_name = format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file"),
        &Uuid::new_v4().to_string()[..8]
    );
    let temp_path = path
        .parent()
        .map(|p| p.join(&temp_name))
        .unwrap_or_else(|| PathBuf::from(&temp_name));

    if let Err(err) = std::fs::write(&temp_path, contents) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(err);
    }
    if let Err(err) = replace_file_atomically(&temp_path, path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(err);
    }
    Ok(())
}

fn register_sqlite_vec() {
    REGISTER_SQLITE_VEC.call_once(|| unsafe {
        #[allow(clippy::missing_transmute_annotations)]
        let init_fn: Option<
            unsafe extern "C" fn(
                *mut rusqlite::ffi::sqlite3,
                *mut *mut std::os::raw::c_char,
                *const rusqlite::ffi::sqlite3_api_routines,
            ) -> std::os::raw::c_int,
        > = Some(std::mem::transmute(sqlite_vec::sqlite3_vec_init as *const ()));
        sqlite3_auto_extension(init_fn);
    });
}

fn migrate_edges_relation_check(conn: &Connection) -> Result<(), DbError> {
    let table_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'edges'",
            [],
            |row| row.get(0),
        )
        .ok();

    let Some(sql) = table_sql else {
        return Ok(());
    };

    if sql.contains("'part_of'") && sql.contains("'fixes'") {
        return Ok(());
    }

    conn.execute_batch(
        r#"
        PRAGMA foreign_keys = OFF;
        BEGIN IMMEDIATE;
        CREATE TABLE edges_migrated (
            source_id TEXT NOT NULL,
            target_id TEXT NOT NULL,
            relation TEXT NOT NULL CHECK(relation IN ('relates_to', 'part_of', 'depends_on', 'fixes', 'contradicts', 'derived_from')),
            weight REAL NOT NULL DEFAULT 0.5,
            fire_count INTEGER NOT NULL DEFAULT 1,
            last_fired_at INTEGER NOT NULL,
            PRIMARY KEY (source_id, target_id, relation),
            FOREIGN KEY (source_id) REFERENCES nodes(id) ON DELETE CASCADE,
            FOREIGN KEY (target_id) REFERENCES nodes(id) ON DELETE CASCADE
        );
        INSERT INTO edges_migrated (source_id, target_id, relation, weight, fire_count, last_fired_at)
        SELECT source_id, target_id, relation, weight, fire_count, last_fired_at FROM edges;
        DROP TABLE edges;
        ALTER TABLE edges_migrated RENAME TO edges;
        CREATE INDEX IF NOT EXISTS idx_edges_source ON edges(source_id);
        CREATE INDEX IF NOT EXISTS idx_edges_target ON edges(target_id);
        COMMIT;
        PRAGMA foreign_keys = ON;
        "#,
    )
    .map_err(|err| DbError::MigrationFailed(format!("edges relation migration failed: {err}")))?;

    Ok(())
}

fn migrate_nodes_metadata_columns(conn: &Connection) -> Result<(), DbError> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(nodes)")
        .map_err(|err| DbError::MigrationFailed(format!("failed to inspect nodes schema: {err}")))?;
    let col_rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|err| DbError::MigrationFailed(format!("failed to read nodes columns: {err}")))?;

    let mut existing_cols = HashSet::new();
    for col in col_rows {
        if let Ok(name) = col {
            existing_cols.insert(name);
        }
    }

    let migrations = [
        ("file_path", "ALTER TABLE nodes ADD COLUMN file_path TEXT"),
        ("file_hash", "ALTER TABLE nodes ADD COLUMN file_hash TEXT"),
        (
            "source_kind",
            "ALTER TABLE nodes ADD COLUMN source_kind TEXT NOT NULL DEFAULT 'manual'",
        ),
        (
            "confidence",
            "ALTER TABLE nodes ADD COLUMN confidence REAL NOT NULL DEFAULT 1.0",
        ),
        (
            "tags",
            "ALTER TABLE nodes ADD COLUMN tags TEXT NOT NULL DEFAULT ''",
        ),
    ];

    for (col_name, ddl) in migrations {
        if !existing_cols.contains(col_name) {
            conn.execute_batch(ddl).map_err(|err| {
                DbError::MigrationFailed(format!("failed to add column {col_name}: {err}"))
            })?;
        }
    }

    Ok(())
}
