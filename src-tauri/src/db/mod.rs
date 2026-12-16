pub mod cartridges;
pub mod importer;
pub mod queries;
pub mod schema;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};

use rusqlite::ffi::sqlite3_auto_extension;
use rusqlite::{params, Connection};
use thiserror::Error;

use crate::brain::embedder::LocalEmbedder;

static REGISTER_SQLITE_VEC: Once = Once::new();

#[derive(Debug, Error)]
pub enum DbError {
    #[error("failed to open brain database at {path}: {reason}")]
    OpenFailed { path: PathBuf, reason: String },
    #[error("schema migration failed: {0}")]
    MigrationFailed(String),
    #[error("query execution failed: {0}")]
    QueryFailed(String),
    #[error("database mutex poisoned")]
    LockPoisoned,
    #[error("embedder error: {0}")]
    Embedder(#[from] crate::brain::embedder::EmbedderError),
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
        self.with_conn(|conn| {
            let tx = conn
                .transaction()
                .map_err(|err| DbError::QueryFailed(err.to_string()))?;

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
            .map_err(|err| DbError::QueryFailed(err.to_string()))?;

            if !seed_starter {
                tx.execute_batch(
                    r#"
                    INSERT INTO meta (key, value) VALUES ('tokens_saved', '0');
                    INSERT INTO meta (key, value) VALUES ('recalls_count', '0');
                    "#,
                )
                .map_err(|err| DbError::QueryFailed(err.to_string()))?;
            }

            tx.commit()
                .map_err(|err| DbError::QueryFailed(err.to_string()))?;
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
        conn.execute_batch(schema::SCHEMA_SQL)
            .map_err(|err| DbError::MigrationFailed(err.to_string()))?;
        migrate_edges_relation_check(&conn)?;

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

    /// Exports a compacted standalone `.brain` cartridge via SQLite `VACUUM INTO`.
    pub fn export_cartridge(&self, target_path: impl AsRef<Path>) -> Result<(), DbError> {
        let target = target_path.as_ref();
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|err| DbError::QueryFailed(err.to_string()))?;
        }
        if target.exists() {
            std::fs::remove_file(target).map_err(|err| DbError::QueryFailed(err.to_string()))?;
        }
        let target_str = target
            .to_str()
            .ok_or_else(|| DbError::QueryFailed("invalid UTF-8 cartridge path".to_string()))?;

        self.with_conn(|conn| {
            conn.execute("VACUUM INTO ?1", params![target_str])
                .map_err(|err| DbError::QueryFailed(err.to_string()))?;
            Ok(())
        })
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
