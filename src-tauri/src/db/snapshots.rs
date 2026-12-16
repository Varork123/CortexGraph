use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::cartridges::sanitize_cartridge_slug;
use super::{map_sqlite_error, BrainDatabase, DbError};

const MAX_SNAPSHOTS_PER_BRAIN: usize = 15;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainSnapshotInfo {
    pub id: String,
    pub path: String,
    pub brain_name: String,
    pub reason: String,
    pub created_at: i64,
    pub size_bytes: u64,
    pub node_count: u64,
}

pub fn default_snapshots_dir_for_brain(brain_path: &Path) -> Option<PathBuf> {
    if brain_path.as_os_str().is_empty() || brain_path.to_str() == Some(":memory:") {
        return None;
    }
    let parent = brain_path.parent()?;
    let base_dir = if parent.file_name().and_then(|s| s.to_str()) == Some("cartridges") {
        parent.parent().unwrap_or(parent)
    } else {
        parent
    };
    let stem = brain_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("default");
    Some(
        base_dir
            .join("snapshots")
            .join(sanitize_cartridge_slug(stem)),
    )
}

pub fn snapshots_dir_for_app(app_data_dir: &Path, brain_path: &Path) -> PathBuf {
    let stem = brain_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("default");
    app_data_dir
        .join("snapshots")
        .join(sanitize_cartridge_slug(stem))
}

fn sanitize_reason(reason: &str) -> String {
    let cleaned: String = reason
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "manual".to_string()
    } else {
        trimmed
    }
}

pub fn create_snapshot_in_dir(
    db: &BrainDatabase,
    snapshots_dir: &Path,
    reason: &str,
) -> Result<BrainSnapshotInfo, DbError> {
    std::fs::create_dir_all(snapshots_dir)
        .map_err(|e| DbError::SnapshotFailed(format!("failed to create snapshots dir: {e}")))?;

    let now = Utc::now().timestamp_millis();
    let clean_reason = sanitize_reason(reason);
    let short_id = &Uuid::new_v4().to_string()[..6];
    let file_name = format!("{now}__{clean_reason}__{short_id}.brain");
    let snap_path = snapshots_dir.join(&file_name);

    db.export_cartridge(&snap_path)?;

    let size_bytes = std::fs::metadata(&snap_path).map(|m| m.len()).unwrap_or(0);
    let node_count = db
        .with_conn(|conn| {
            conn.query_row("SELECT COUNT(*) FROM nodes", [], |row| row.get::<_, i64>(0))
                .map_err(map_sqlite_error)
        })
        .unwrap_or(0)
        .max(0) as u64;

    prune_old_snapshots(snapshots_dir, MAX_SNAPSHOTS_PER_BRAIN);

    Ok(BrainSnapshotInfo {
        id: file_name,
        path: snap_path.display().to_string(),
        brain_name: db.display_name(),
        reason: clean_reason,
        created_at: now,
        size_bytes,
        node_count,
    })
}

pub fn list_snapshots_in_dir(snapshots_dir: &Path, brain_name: &str) -> Vec<BrainSnapshotInfo> {
    let Ok(entries) = std::fs::read_dir(snapshots_dir) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("brain") {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(fname);
        let parts: Vec<&str> = stem.split("__").collect();
        let created_at = parts
            .first()
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let reason = parts
            .get(1)
            .map(|s| (*s).to_string())
            .unwrap_or_else(|| "manual".to_string());
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        let node_count = read_snapshot_node_count(&path).unwrap_or(0);

        out.push(BrainSnapshotInfo {
            id: fname.to_string(),
            path: path.display().to_string(),
            brain_name: brain_name.to_string(),
            reason,
            created_at,
            size_bytes,
            node_count,
        });
    }

    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
    out
}

pub fn restore_snapshot_from_path(
    db: &BrainDatabase,
    snapshot_path: &Path,
    safety_snapshots_dir: Option<&Path>,
) -> Result<BrainSnapshotInfo, DbError> {
    if !snapshot_path.exists() {
        return Err(DbError::SnapshotFailed(format!(
            "snapshot file does not exist: {}",
            snapshot_path.display()
        )));
    }

    // Open and validate snapshot first before touching active DB
    let snap_db = BrainDatabase::open_cartridge(snapshot_path)?;

    #[allow(clippy::type_complexity)]
    let (nodes, edges, revisions, metas, vecs): (
        Vec<(
            String,
            String,
            String,
            String,
            i64,
            f64,
            f64,
            i64,
            i64,
            i64,
            i64,
            i64,
            Option<String>,
            Option<String>,
            String,
            f64,
            String,
        )>,
        Vec<(String, String, String, f64, i64, i64)>,
        Vec<(String, String, String, String, String, String, i64)>,
        Vec<(String, String)>,
        Vec<(String, Vec<u8>)>,
    ) = snap_db.with_conn(|conn| {
        let mut n_stmt = conn
            .prepare(
                r#"
                SELECT id, title, content, node_type, pinned, strength, retention,
                       access_count, token_estimate, created_at, last_accessed_at, updated_at,
                       file_path, file_hash, source_kind, confidence, tags
                FROM nodes
                "#,
            )
            .map_err(map_sqlite_error)?;
        let n_rows = n_stmt
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                    row.get(11)?,
                    row.get(12)?,
                    row.get(13)?,
                    row.get(14)?,
                    row.get(15)?,
                    row.get(16)?,
                ))
            })
            .map_err(map_sqlite_error)?;
        let mut nodes = Vec::new();
        for r in n_rows {
            nodes.push(r.map_err(map_sqlite_error)?);
        }

        let mut e_stmt = conn
            .prepare(
                "SELECT source_id, target_id, relation, weight, fire_count, last_fired_at FROM edges",
            )
            .map_err(map_sqlite_error)?;
        let e_rows = e_stmt
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .map_err(map_sqlite_error)?;
        let mut edges = Vec::new();
        for r in e_rows {
            edges.push(r.map_err(map_sqlite_error)?);
        }

        let mut r_stmt = conn
            .prepare(
                "SELECT id, node_id, superseded_by_id, reason, previous_title, previous_content, created_at FROM node_revisions",
            )
            .map_err(map_sqlite_error)?;
        let r_rows = r_stmt
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })
            .map_err(map_sqlite_error)?;
        let mut revisions = Vec::new();
        for r in r_rows {
            revisions.push(r.map_err(map_sqlite_error)?);
        }

        let mut m_stmt = conn
            .prepare("SELECT key, value FROM meta")
            .map_err(map_sqlite_error)?;
        let m_rows = m_stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(map_sqlite_error)?;
        let mut metas = Vec::new();
        for r in m_rows {
            metas.push(r.map_err(map_sqlite_error)?);
        }

        let mut v_stmt = conn
            .prepare("SELECT node_id, CAST(embedding AS BLOB) FROM vec_nodes")
            .map_err(map_sqlite_error)?;
        let v_rows = v_stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(map_sqlite_error)?;
        let mut vecs = Vec::new();
        for r in v_rows {
            vecs.push(r.map_err(map_sqlite_error)?);
        }

        Ok((nodes, edges, revisions, metas, vecs))
    })?;

    drop(snap_db);

    // Save a safety snapshot before overwriting active DB
    if let Some(dir) = safety_snapshots_dir {
        let _ = create_snapshot_in_dir(db, dir, "pre-restore");
    }

    let restored_count = nodes.len() as u64;

    db.with_write_tx(|tx| {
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

        for (
            id,
            title,
            content,
            node_type,
            pinned,
            strength,
            retention,
            access_count,
            token_estimate,
            created_at,
            last_accessed_at,
            updated_at,
            file_path,
            file_hash,
            source_kind,
            confidence,
            tags,
        ) in &nodes
        {
            tx.execute(
                r#"
                INSERT INTO nodes (
                    id, title, content, node_type, pinned, strength, retention,
                    access_count, token_estimate, created_at, last_accessed_at, updated_at,
                    file_path, file_hash, source_kind, confidence, tags
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                "#,
                params![
                    id,
                    title,
                    content,
                    node_type,
                    pinned,
                    strength,
                    retention,
                    access_count,
                    token_estimate,
                    created_at,
                    last_accessed_at,
                    updated_at,
                    file_path,
                    file_hash,
                    source_kind,
                    confidence,
                    tags,
                ],
            )
            .map_err(map_sqlite_error)?;
        }

        for (node_id, blob) in &vecs {
            tx.execute(
                "INSERT INTO vec_nodes (node_id, embedding) VALUES (?1, ?2)",
                params![node_id, blob],
            )
            .map_err(map_sqlite_error)?;
        }

        for (src, dst, rel, weight, fires, last_fired_at) in &edges {
            tx.execute(
                r#"
                INSERT INTO edges (source_id, target_id, relation, weight, fire_count, last_fired_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                "#,
                params![src, dst, rel, weight, fires, last_fired_at],
            )
            .map_err(map_sqlite_error)?;
        }

        for (id, node_id, superseded_by_id, reason, prev_title, prev_content, created_at) in
            &revisions
        {
            tx.execute(
                r#"
                INSERT INTO node_revisions (
                    id, node_id, superseded_by_id, reason, previous_title, previous_content, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                "#,
                params![
                    id,
                    node_id,
                    superseded_by_id,
                    reason,
                    prev_title,
                    prev_content,
                    created_at,
                ],
            )
            .map_err(map_sqlite_error)?;
        }

        for (key, value) in &metas {
            tx.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)",
                params![key, value],
            )
            .map_err(map_sqlite_error)?;
        }

        Ok(())
    })?;

    let fname = snapshot_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("snapshot.brain")
        .to_string();
    let stem = snapshot_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&fname);
    let parts: Vec<&str> = stem.split("__").collect();
    let created_at = parts
        .first()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or_else(|| Utc::now().timestamp_millis());
    let reason = parts
        .get(1)
        .map(|s| (*s).to_string())
        .unwrap_or_else(|| "manual".to_string());
    let size_bytes = std::fs::metadata(snapshot_path)
        .map(|m| m.len())
        .unwrap_or(0);

    Ok(BrainSnapshotInfo {
        id: fname,
        path: snapshot_path.display().to_string(),
        brain_name: db.display_name(),
        reason,
        created_at,
        size_bytes,
        node_count: restored_count,
    })
}

fn read_snapshot_node_count(path: &Path) -> Option<u64> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM nodes", [], |row| row.get(0))
        .ok()?;
    Some(count.max(0) as u64)
}

fn prune_old_snapshots(snapshots_dir: &Path, max_keep: usize) {
    let mut items = list_snapshots_in_dir(snapshots_dir, "");
    if items.len() <= max_keep {
        return;
    }
    for old in items.drain(max_keep..) {
        let _ = std::fs::remove_file(old.path);
    }
}
