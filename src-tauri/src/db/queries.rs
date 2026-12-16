use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::brain::embedder::f32_slice_to_le_bytes;
use crate::brain::plasticity::{
    compute_ebbinghaus_retention, reinforce_strength, reinforce_synapse_weight,
};

use super::{map_sqlite_error, BrainDatabase, DbError};

const DAY_MS: i64 = 86_400_000;
const RRF_K: f64 = 60.0;
const MIN_TRAVERSAL_WEIGHT: f64 = 0.25;
pub const AT_RISK_RETENTION_THRESHOLD: f64 = 0.45;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeType {
    Core,
    #[default]
    Semantic,
    Episodic,
    Archive,
}

impl NodeType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Semantic => "semantic",
            Self::Episodic => "episodic",
            Self::Archive => "archive",
        }
    }

    pub fn from_db(value: &str) -> Result<Self, DbError> {
        match value {
            "core" => Ok(Self::Core),
            "semantic" => Ok(Self::Semantic),
            "episodic" => Ok(Self::Episodic),
            "archive" => Ok(Self::Archive),
            other => Err(DbError::QueryFailed(format!("unknown node_type: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EdgeRelation {
    RelatesTo,
    PartOf,
    DependsOn,
    Fixes,
    Contradicts,
    DerivedFrom,
}

impl EdgeRelation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RelatesTo => "relates_to",
            Self::PartOf => "part_of",
            Self::DependsOn => "depends_on",
            Self::Fixes => "fixes",
            Self::Contradicts => "contradicts",
            Self::DerivedFrom => "derived_from",
        }
    }

    pub fn from_db(value: &str) -> Result<Self, DbError> {
        match value {
            "relates_to" => Ok(Self::RelatesTo),
            "part_of" => Ok(Self::PartOf),
            "depends_on" => Ok(Self::DependsOn),
            "fixes" => Ok(Self::Fixes),
            "contradicts" => Ok(Self::Contradicts),
            "derived_from" => Ok(Self::DerivedFrom),
            other => Err(DbError::QueryFailed(format!("unknown relation: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryNodeRecord {
    pub id: String,
    pub title: String,
    pub content: String,
    pub node_type: NodeType,
    pub pinned: bool,
    pub strength: f64,
    pub retention: f64,
    pub access_count: u64,
    pub token_estimate: u64,
    pub created_at: i64,
    pub last_accessed_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub file_hash: Option<String>,
    #[serde(default = "default_source_kind")]
    pub source_kind: String,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub tags: String,
}

fn default_source_kind() -> String {
    "manual".to_string()
}

fn default_confidence() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryEdgeRecord {
    pub source_id: String,
    pub target_id: String,
    pub relation: EdgeRelation,
    pub weight: f64,
    pub fire_count: u64,
    pub last_fired_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeRevisionRecord {
    pub id: String,
    pub node_id: String,
    pub superseded_by_id: String,
    pub reason: String,
    pub previous_title: String,
    pub previous_content: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphSnapshot {
    pub nodes: Vec<MemoryNodeRecord>,
    pub edges: Vec<MemoryEdgeRecord>,
    pub tokens_saved: u64,
    pub recalls_count: u64,
    pub ram_usage_mb: f64,
    pub active_brain_path: String,
    pub active_brain_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncFingerprint {
    pub data_version: i64,
    pub max_updated_at: i64,
    pub max_accessed_at: i64,
    pub node_count: i64,
    pub recalls_count: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitNodeInput {
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub node_type: NodeType,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub link_to_id: Option<String>,
    #[serde(default)]
    pub relation: Option<EdgeRelation>,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub file_hash: Option<String>,
    #[serde(default)]
    pub source_kind: Option<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub tags: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNodeInput {
    pub title: Option<String>,
    pub content: Option<String>,
    pub node_type: Option<NodeType>,
    pub pinned: Option<bool>,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub file_hash: Option<String>,
    #[serde(default)]
    pub source_kind: Option<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub tags: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContradictionFlag {
    pub existing_node_id: String,
    pub existing_title: String,
    pub reason: String,
    pub severity: String,
    pub similarity: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedNodeSummary {
    pub id: String,
    pub title: String,
    pub node_type: NodeType,
    pub relation: EdgeRelation,
    pub weight: f64,
    pub similarity: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitNodeResult {
    pub node: MemoryNodeRecord,
    pub created_edges: Vec<MemoryEdgeRecord>,
    pub linked_nodes: Vec<LinkedNodeSummary>,
    pub potential_contradictions: Vec<String>,
    pub contradiction_flags: Vec<ContradictionFlag>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallHit {
    pub node: MemoryNodeRecord,
    pub score: f64,
    pub hop: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StaleFileEntry {
    pub node_id: String,
    pub node_title: String,
    pub node_type: NodeType,
    pub file_path: String,
    pub status: String,
    pub stored_hash: Option<String>,
    pub current_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainHealthReport {
    pub total_nodes: usize,
    pub active_nodes: usize,
    pub archived_nodes: usize,
    pub pinned_nodes: usize,
    pub at_risk_nodes: usize,
    pub contradiction_edges: usize,
    pub contradiction_nodes: usize,
    pub grounded_nodes: usize,
    pub stale_files_count: usize,
    pub missing_files_count: usize,
    pub stale_files: Vec<StaleFileEntry>,
    pub tokens_saved: u64,
    pub recalls_count: u64,
    pub avg_retention: f64,
    pub snapshots_count: usize,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallResult {
    pub query: String,
    pub matched_node_ids: Vec<String>,
    pub activated_edge_keys: Vec<String>,
    pub estimated_tokens_saved: u64,
    pub hits: Vec<RecallHit>,
}

pub fn estimate_tokens(text: &str) -> u64 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    ((trimmed.chars().count() as f64) / 3.5).ceil().max(12.0) as u64
}

pub fn compute_rrf_score(ranks: &[Option<usize>], k: f64) -> f64 {
    ranks
        .iter()
        .flatten()
        .map(|rank| 1.0 / (k + (*rank as f64) + 1.0))
        .sum()
}

pub fn seed_if_empty(db: &BrainDatabase) -> Result<(), DbError> {
    let count: i64 = db.with_conn(|conn| {
        conn.query_row("SELECT COUNT(*) FROM nodes", [], |row| row.get(0))
            .map_err(|e| DbError::QueryFailed(e.to_string()))
    })?;

    if count > 0 {
        return Ok(());
    }

    let now = Utc::now().timestamp_millis();
    let starter_nodes = vec![
        (
            "core-architecture",
            "CortexGraph Core",
            "Локальная нейронная память (~15-25 MB) на Rust + Tauri v2 + Svelte 5. Единый файл `default.brain` на SQLite (sqlite-vec + FTS5).",
            NodeType::Core,
            true,
            18.0,
            1.0,
            24_u64,
            now - 14 * DAY_MS,
            now - 3_600_000,
        ),
        (
            "sem-sqlite-vec",
            "SQLite + sqlite-vec + FTS5",
            "Гибридный поиск RRF объединяет косинусную близость (`vec_nodes`), BM25 (`fts_nodes`) и обход 1-2 шагов по синапсам (`edges`).",
            NodeType::Semantic,
            true,
            12.0,
            0.96,
            15_u64,
            now - 10 * DAY_MS,
            now - 2 * DAY_MS,
        ),
        (
            "sem-onnx-embedder",
            "ONNX Local Embedder",
            "Вычисление 384-мерных эмбеддингов локально на CPU без отправки данных во внешние API и без траты платных токенов.",
            NodeType::Semantic,
            false,
            9.0,
            0.89,
            11_u64,
            now - 8 * DAY_MS,
            now - DAY_MS,
        ),
        (
            "sem-mcp-bridge",
            "MCP JSON-RPC Bridge",
            "Встроенный сервер `memory_recall`, `memory_commit`, `memory_reinforce` для Claude Code, Cursor, Antigravity и OpenCode.",
            NodeType::Core,
            true,
            14.0,
            0.98,
            19_u64,
            now - 12 * DAY_MS,
            now - 7_200_000,
        ),
        (
            "epi-ebbinghaus",
            "Кривая забывания Эббингауза",
            "Формула `W(t) = W_0 * exp(-lambda * dt)`. Полезные нейроны укрепляются через `memory_reinforce`, слабые архивируются в «Фазе сна».",
            NodeType::Episodic,
            false,
            6.0,
            0.78,
            7_u64,
            now - 5 * DAY_MS,
            now - 2 * DAY_MS,
        ),
        (
            "epi-sleep-phase",
            "Фаза сна (Консолидация)",
            "Фоновая дедупликация похожих узлов, перенос синапсов, ослабление неиспользуемых связей и перевод старых слабых записей в `archive`.",
            NodeType::Episodic,
            false,
            5.0,
            0.72,
            5_u64,
            now - 4 * DAY_MS,
            now - 2 * DAY_MS,
        ),
        (
            "epi-tauri-window",
            "Tauri Window #06080d",
            "Конфигурация окна `1360x840`, заголовок `CortexGraph — Neural Agent Memory`, строгая изоляция UI от логики памяти.",
            NodeType::Episodic,
            false,
            4.0,
            0.64,
            4_u64,
            now - 3 * DAY_MS,
            now - 2 * DAY_MS,
        ),
        (
            "arch-legacy-vector",
            "Отброшенная идея: Docker Qdrant",
            "Отказались от отдельного Docker-контейнера Qdrant ради экономии RAM и простоты переносимого файла `default.brain`.",
            NodeType::Archive,
            false,
            2.5,
            0.21,
            2_u64,
            now - 16 * DAY_MS,
            now - 12 * DAY_MS,
        ),
    ];

    let mut prepared_vecs: Vec<(String, Vec<u8>)> = Vec::with_capacity(starter_nodes.len());
    for (id, title, content, ..) in &starter_nodes {
        let emb = db.embedder().embed_text(&format!("{title}\n{content}"))?;
        prepared_vecs.push(((*id).to_string(), f32_slice_to_le_bytes(&emb)));
    }

    db.with_conn(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        tx.execute("DELETE FROM vec_nodes", [])
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        tx.execute("DELETE FROM fts_nodes", [])
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        for (
            idx,
            (
                id,
                title,
                content,
                node_type,
                pinned,
                strength,
                retention,
                access_count,
                created_at,
                last_accessed_at,
            ),
        ) in starter_nodes.iter().enumerate()
        {
            let tokens = estimate_tokens(&format!("{title} {content}"));
            tx.execute(
                r#"
                INSERT INTO nodes (
                    id, title, content, node_type, pinned, strength, retention,
                    access_count, token_estimate, created_at, last_accessed_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
                "#,
                params![
                    id,
                    title,
                    content,
                    node_type.as_str(),
                    i64::from(*pinned),
                    strength,
                    retention,
                    *access_count as i64,
                    tokens as i64,
                    created_at,
                    last_accessed_at,
                ],
            )
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            if let Some((vec_id, blob)) = prepared_vecs.get(idx) {
                tx.execute(
                    "INSERT INTO vec_nodes (node_id, embedding) VALUES (?1, ?2)",
                    params![vec_id, blob],
                )
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            }
        }

        let starter_edges = [
            ("core-architecture", "sem-sqlite-vec", EdgeRelation::DependsOn, 0.92, 14_i64),
            ("core-architecture", "sem-mcp-bridge", EdgeRelation::DependsOn, 0.95, 16_i64),
            ("core-architecture", "epi-tauri-window", EdgeRelation::RelatesTo, 0.70, 5_i64),
            ("sem-sqlite-vec", "sem-onnx-embedder", EdgeRelation::DependsOn, 0.88, 11_i64),
            ("sem-sqlite-vec", "arch-legacy-vector", EdgeRelation::Contradicts, 0.35, 2_i64),
            ("sem-mcp-bridge", "epi-ebbinghaus", EdgeRelation::RelatesTo, 0.76, 8_i64),
            ("epi-ebbinghaus", "epi-sleep-phase", EdgeRelation::DerivedFrom, 0.84, 7_i64),
            ("sem-onnx-embedder", "epi-sleep-phase", EdgeRelation::RelatesTo, 0.65, 4_i64),
        ];

        for (src, dst, rel, weight, fires) in starter_edges {
            tx.execute(
                r#"
                INSERT INTO edges (source_id, target_id, relation, weight, fire_count, last_fired_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                "#,
                params![src, dst, rel.as_str(), weight, fires, now - DAY_MS],
            )
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        }

        tx.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('tokens_saved', '0')",
            [],
        )
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        tx.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('recalls_count', '0')",
            [],
        )
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        tx.commit().map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(())
    })
}

/// Measures actual process Resident Set Size / Working Set in MiB with a safe fallback.
pub fn measure_process_ram_mb() -> f64 {
    const FALLBACK_RAM_MB: f64 = 16.0;

    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::mem::{size_of, zeroed};

        #[repr(C)]
        #[allow(non_snake_case)]
        struct ProcessMemoryCounters {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut c_void;
            fn K32GetProcessMemoryInfo(
                process: *mut c_void,
                ppsmem_counters: *mut ProcessMemoryCounters,
                cb: u32,
            ) -> i32;
        }

        unsafe {
            let mut counters: ProcessMemoryCounters = zeroed();
            counters.cb = size_of::<ProcessMemoryCounters>() as u32;
            let ok = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb);
            if ok != 0 && counters.working_set_size > 0 {
                let mb = counters.working_set_size as f64 / (1024.0 * 1024.0);
                return (mb * 10.0).round() / 10.0;
            }
        }
        return FALLBACK_RAM_MB;
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(statm) = std::fs::read_to_string("/proc/self/statm") {
            if let Some(rss_pages_str) = statm.split_whitespace().nth(1) {
                if let Ok(rss_pages) = rss_pages_str.parse::<u64>() {
                    let bytes = rss_pages.saturating_mul(4096);
                    let mb = bytes as f64 / (1024.0 * 1024.0);
                    if mb > 0.0 {
                        return (mb * 10.0).round() / 10.0;
                    }
                }
            }
        }
        return FALLBACK_RAM_MB;
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        FALLBACK_RAM_MB
    }
}

pub fn load_graph_snapshot(db: &BrainDatabase) -> Result<GraphSnapshot, DbError> {
    let active_brain_path = db.path().display().to_string();
    let active_brain_name = db.display_name();
    let ram_usage_mb = measure_process_ram_mb();
    db.with_conn(|conn| {
        let nodes = load_all_nodes_conn(conn)?;
        let edges = load_all_edges_conn(conn)?;
        let tokens_saved = get_meta_u64(conn, "tokens_saved")?.unwrap_or(0);
        let recalls_count = get_meta_u64(conn, "recalls_count")?.unwrap_or(0);

        Ok(GraphSnapshot {
            nodes,
            edges,
            tokens_saved,
            recalls_count,
            ram_usage_mb,
            active_brain_path,
            active_brain_name,
        })
    })
}

pub fn load_node_by_id(
    db: &BrainDatabase,
    id: &str,
) -> Result<Option<MemoryNodeRecord>, DbError> {
    db.with_conn(|conn| load_node_by_id_conn(conn, id))
}

pub fn load_recent_revisions(
    db: &BrainDatabase,
    limit: usize,
) -> Result<Vec<NodeRevisionRecord>, DbError> {
    let clamped = limit.clamp(1, 50) as i64;
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                r#"
                SELECT id, node_id, superseded_by_id, reason, previous_title, previous_content, created_at
                FROM node_revisions
                ORDER BY created_at DESC
                LIMIT ?1
                "#,
            )
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let rows = stmt
            .query_map(params![clamped], |row| {
                Ok(NodeRevisionRecord {
                    id: row.get(0)?,
                    node_id: row.get(1)?,
                    superseded_by_id: row.get(2)?,
                    reason: row.get(3)?,
                    previous_title: row.get(4)?,
                    previous_content: row.get(5)?,
                    created_at: row.get(6)?,
                })
            })
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| DbError::QueryFailed(e.to_string()))?);
        }
        Ok(out)
    })
}

pub fn load_node_revisions(
    db: &BrainDatabase,
    node_id: &str,
) -> Result<Vec<NodeRevisionRecord>, DbError> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                r#"
                SELECT id, node_id, superseded_by_id, reason, previous_title, previous_content, created_at
                FROM node_revisions
                WHERE node_id = ?1 OR superseded_by_id = ?1
                ORDER BY created_at DESC
                "#,
            )
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let rows = stmt
            .query_map(params![node_id], |row| {
                Ok(NodeRevisionRecord {
                    id: row.get(0)?,
                    node_id: row.get(1)?,
                    superseded_by_id: row.get(2)?,
                    reason: row.get(3)?,
                    previous_title: row.get(4)?,
                    previous_content: row.get(5)?,
                    created_at: row.get(6)?,
                })
            })
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| DbError::QueryFailed(e.to_string()))?);
        }
        Ok(out)
    })
}

pub fn read_sync_fingerprint(db: &BrainDatabase) -> Result<SyncFingerprint, DbError> {
    db.with_conn(|conn| {
        let data_version: i64 = conn
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let (node_count, max_updated_at, max_accessed_at): (i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(MAX(updated_at), 0), COALESCE(MAX(last_accessed_at), 0) FROM nodes",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let recalls_count = get_meta_u64(conn, "recalls_count")?.unwrap_or(0);

        Ok(SyncFingerprint {
            data_version,
            max_updated_at,
            max_accessed_at,
            node_count,
            recalls_count,
        })
    })
}

pub fn find_recent_nodes_since(
    db: &BrainDatabase,
    since_updated_at: i64,
    since_accessed_at: i64,
) -> Result<(Vec<MemoryNodeRecord>, Vec<String>), DbError> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                r#"
                SELECT id, title, content, node_type, pinned, strength, retention,
                       access_count, token_estimate, created_at, last_accessed_at, updated_at,
                       file_path, file_hash, source_kind, confidence, tags
                FROM nodes
                WHERE updated_at > ?1 OR last_accessed_at > ?2
                ORDER BY updated_at DESC
                LIMIT 12
                "#,
            )
            .map_err(map_sqlite_error)?;

        let rows = stmt
            .query_map(params![since_updated_at, since_accessed_at], row_to_node)
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let mut nodes = Vec::new();
        for row in rows {
            nodes.push(row.map_err(|e| DbError::QueryFailed(e.to_string()))?);
        }

        let mut contra_stmt = conn
            .prepare(
                "SELECT target_id FROM edges WHERE relation = 'contradicts' AND last_fired_at > ?1",
            )
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let contra_rows = contra_stmt
            .query_map(params![since_updated_at], |row| row.get::<_, String>(0))
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let mut contradictions = Vec::new();
        for row in contra_rows {
            contradictions.push(row.map_err(|e| DbError::QueryFailed(e.to_string()))?);
        }

        Ok((nodes, contradictions))
    })
}

pub fn commit_node(
    db: &BrainDatabase,
    input: CommitNodeInput,
) -> Result<CommitNodeResult, DbError> {
    let title = if input.title.trim().is_empty() {
        "Новый нейрон".to_string()
    } else {
        input.title.trim().to_string()
    };
    let content = input.content.trim().to_string();
    if title.is_empty() && content.is_empty() {
        return Err(DbError::QueryFailed(
            "node title and content cannot both be empty".to_string(),
        ));
    }

    let now = Utc::now().timestamp_millis();
    let id = format!("node-{}", &Uuid::new_v4().to_string()[..8]);
    let pinned = input.pinned.unwrap_or(input.node_type == NodeType::Core);
    let strength = if input.node_type == NodeType::Core {
        14.0
    } else {
        6.0
    };
    let token_estimate = estimate_tokens(&format!("{title} {content}"));
    let clean_file_path = input
        .file_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let resolved_hash = input.file_hash.clone().or_else(|| {
        clean_file_path
            .as_deref()
            .and_then(|p| compute_file_hash(Path::new(p)))
    });
    let source_kind = input
        .source_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("manual")
        .to_string();
    let confidence = input.confidence.unwrap_or(1.0).clamp(0.05, 1.0);
    let merged_tags = normalize_and_merge_tags(
        input.tags.as_deref().unwrap_or(""),
        &format!("{title} {content}"),
    );

    let embedding = db.embedder().embed_text(&format!("{title}\n{content}"))?;
    let embedding_bytes = f32_slice_to_le_bytes(&embedding);

    let node = MemoryNodeRecord {
        id: id.clone(),
        title,
        content,
        node_type: input.node_type,
        pinned,
        strength,
        retention: 1.0,
        access_count: 1,
        token_estimate,
        created_at: now,
        last_accessed_at: now,
        updated_at: now,
        file_path: clean_file_path,
        file_hash: resolved_hash,
        source_kind,
        confidence,
        tags: merged_tags,
    };

    let mut created_edges = Vec::new();
    let mut linked_nodes = Vec::new();
    let mut potential_contradictions = Vec::new();
    let mut contradiction_flags = Vec::new();

    db.with_conn(|conn| {
        let similar_candidates = vector_knn_conn(conn, &embedding_bytes, 10)?;
        let existing_nodes = load_all_nodes_conn(conn)?;
        let existing_map: HashMap<String, MemoryNodeRecord> =
            existing_nodes.into_iter().map(|n| (n.id.clone(), n)).collect();

        let new_full_text = format!("{} {}", node.title, node.content);
        let mut candidate_scores: HashMap<String, (MemoryNodeRecord, f64, f64, f64, usize)> =
            HashMap::new();

        for (cand_id, distance) in &similar_candidates {
            if let Some(existing) = existing_map.get(cand_id) {
                let vec_sim = (1.0 - (distance * distance) / 2.0).clamp(0.0, 1.0);
                let lex_overlap = lexical_topic_overlap(
                    &new_full_text,
                    &format!("{} {}", existing.title, existing.content),
                );
                let (term_score, shared_terms) = auto_link_term_score(
                    &new_full_text,
                    &format!("{} {}", existing.title, existing.content),
                );
                let combined = (vec_sim * 0.72 + term_score.max(lex_overlap) * 0.55).clamp(0.0, 1.0);
                candidate_scores.insert(
                    cand_id.clone(),
                    (existing.clone(), combined, vec_sim, lex_overlap.max(term_score), shared_terms),
                );
            }
        }

        // Also check lexical topic overlap for nodes outside top-K vector KNN
        for existing in existing_map.values() {
            if candidate_scores.contains_key(&existing.id) {
                continue;
            }
            let existing_text = format!("{} {}", existing.title, existing.content);
            let lex_overlap = lexical_topic_overlap(&new_full_text, &existing_text);
            let (term_score, shared_terms) = auto_link_term_score(&new_full_text, &existing_text);
            let best_lex = lex_overlap.max(term_score);
            if best_lex >= 0.15 || shared_terms >= 2 {
                candidate_scores.insert(
                    existing.id.clone(),
                    (existing.clone(), best_lex * 0.85, 0.0, best_lex, shared_terms),
                );
            }
        }

        let mut candidate_sims: Vec<(MemoryNodeRecord, f64, f64, f64, usize)> =
            candidate_scores.into_values().collect();
        candidate_sims.sort_by(|a, b| b.1.total_cmp(&a.1));

        let tx = conn
            .transaction()
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        tx.execute(
            r#"
            INSERT INTO nodes (
                id, title, content, node_type, pinned, strength, retention,
                access_count, token_estimate, created_at, last_accessed_at, updated_at,
                file_path, file_hash, source_kind, confidence, tags
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
            "#,
            params![
                node.id,
                node.title,
                node.content,
                node.node_type.as_str(),
                i64::from(node.pinned),
                node.strength,
                node.retention,
                node.access_count as i64,
                node.token_estimate as i64,
                node.created_at,
                node.last_accessed_at,
                node.updated_at,
                node.file_path,
                node.file_hash,
                node.source_kind,
                node.confidence,
                node.tags,
            ],
        )
        .map_err(map_sqlite_error)?;

        tx.execute(
            "INSERT INTO vec_nodes (node_id, embedding) VALUES (?1, ?2)",
            params![node.id, embedding_bytes],
        )
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let mut already_linked_ids: HashSet<String> = HashSet::new();

        // Check contradictions against non-archive candidates
        for (existing, combined, vec_sim, lex_overlap, _) in &candidate_sims {
            if existing.node_type == NodeType::Archive {
                continue;
            }
            let conflict_sim = (*combined).max(*vec_sim).max(*lex_overlap);
            if let Some((reason, severity)) = detect_conflict(&node, existing, conflict_sim) {
                potential_contradictions.push(existing.id.clone());
                contradiction_flags.push(ContradictionFlag {
                    existing_node_id: existing.id.clone(),
                    existing_title: existing.title.clone(),
                    reason: reason.clone(),
                    severity,
                    similarity: (conflict_sim * 1000.0).round() / 1000.0,
                });

                if let Some(edge) = insert_edge_tx(
                    &tx,
                    &node.id,
                    &existing.id,
                    EdgeRelation::Contradicts,
                    0.85,
                    now,
                )? {
                    already_linked_ids.insert(existing.id.clone());
                    created_edges.push(edge);
                    linked_nodes.push(LinkedNodeSummary {
                        id: existing.id.clone(),
                        title: existing.title.clone(),
                        node_type: existing.node_type,
                        relation: EdgeRelation::Contradicts,
                        weight: 0.85,
                        similarity: (conflict_sim * 1000.0).round() / 1000.0,
                        reason: reason.clone(),
                    });
                }

                // Record immutable revision link without modifying or deleting the previous node
                let rev_id = format!("rev-{}", &Uuid::new_v4().to_string()[..8]);
                tx.execute(
                    r#"
                    INSERT INTO node_revisions (
                        id, node_id, superseded_by_id, reason, previous_title, previous_content, created_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                    "#,
                    params![
                        rev_id,
                        existing.id,
                        node.id,
                        reason,
                        existing.title,
                        existing.content,
                        now
                    ],
                )
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            }
        }

        if let Some(target_id) = input.link_to_id.as_ref().filter(|s| !s.is_empty()) {
            let rel = input.relation.unwrap_or(EdgeRelation::RelatesTo);
            if !already_linked_ids.contains(target_id)
                || input.relation.is_some_and(|explicit| explicit != EdgeRelation::Contradicts)
            {
                if let Some(edge) = insert_edge_tx(&tx, &node.id, target_id, rel, 0.80, now)? {
                    already_linked_ids.insert(target_id.clone());
                    created_edges.push(edge);
                    if let Some(target_node) = existing_map.get(target_id) {
                        linked_nodes.push(LinkedNodeSummary {
                            id: target_node.id.clone(),
                            title: target_node.title.clone(),
                            node_type: target_node.node_type,
                            relation: rel,
                            weight: 0.80,
                            similarity: 1.0,
                            reason: "Явная связь при создании".to_string(),
                        });
                    }
                }
            }
        }

        // Smart semantic auto-linking to up to 3 closest active nodes
        let max_auto_links = if input.link_to_id.as_ref().is_some_and(|s| !s.is_empty()) {
            2
        } else {
            3
        };
        let mut auto_added = 0usize;

        for (existing, combined, vec_sim, lex_overlap, shared_terms) in &candidate_sims {
            if auto_added >= max_auto_links {
                break;
            }
            if existing.node_type == NodeType::Archive || already_linked_ids.contains(&existing.id) {
                continue;
            }
            let qualifies =
                *combined >= 0.17 || *vec_sim >= 0.23 || *lex_overlap >= 0.17 || *shared_terms >= 3;
            if !qualifies && !(created_edges.is_empty() && *vec_sim >= 0.12 && auto_added == 0) {
                continue;
            }

            let (inferred_rel, reason) = if auto_added == 0 && input.link_to_id.is_none() {
                if let Some(explicit_rel) = input.relation {
                    (explicit_rel, "Заданный тип связи".to_string())
                } else {
                    infer_edge_relation(&node, existing)
                }
            } else {
                infer_edge_relation(&node, existing)
            };

            let score = (*combined).max(*vec_sim).max(*lex_overlap);
            let weight = ((0.45 + score * 0.48).clamp(0.42, 0.95) * 1000.0).round() / 1000.0;
            if let Some(edge) = insert_edge_tx(&tx, &node.id, &existing.id, inferred_rel, weight, now)? {
                already_linked_ids.insert(existing.id.clone());
                created_edges.push(edge);
                linked_nodes.push(LinkedNodeSummary {
                    id: existing.id.clone(),
                    title: existing.title.clone(),
                    node_type: existing.node_type,
                    relation: inferred_rel,
                    weight,
                    similarity: (score * 1000.0).round() / 1000.0,
                    reason,
                });
                auto_added += 1;
            }
        }

        tx.commit().map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(())
    })?;

    Ok(CommitNodeResult {
        node,
        created_edges,
        linked_nodes,
        potential_contradictions,
        contradiction_flags,
    })
}

pub fn update_node(
    db: &BrainDatabase,
    id: &str,
    patch: UpdateNodeInput,
) -> Result<MemoryNodeRecord, DbError> {
    let existing = db
        .with_conn(|conn| load_node_by_id_conn(conn, id))?
        .ok_or_else(|| DbError::QueryFailed(format!("node not found: {id}")))?;

    let next_title = patch.title.unwrap_or(existing.title);
    let next_content = patch.content.unwrap_or(existing.content);
    let next_type = patch.node_type.unwrap_or(existing.node_type);
    let next_pinned = patch.pinned.unwrap_or(existing.pinned);
    let next_retention = if next_pinned { 1.0 } else { existing.retention };
    let next_tokens = estimate_tokens(&format!("{next_title} {next_content}"));
    let next_file_path = match patch.file_path {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        None => existing.file_path,
    };
    let next_file_hash = match patch.file_hash {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        None => existing.file_hash,
    };
    let next_source_kind = patch
        .source_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or(existing.source_kind);
    let next_confidence = patch
        .confidence
        .map(|c| c.clamp(0.05, 1.0))
        .unwrap_or(existing.confidence);
    let next_tags = normalize_and_merge_tags(
        patch.tags.as_deref().unwrap_or(&existing.tags),
        &format!("{next_title} {next_content}"),
    );
    let now = Utc::now().timestamp_millis();

    let embedding = db
        .embedder()
        .embed_text(&format!("{next_title}\n{next_content}"))?;
    let embedding_bytes = f32_slice_to_le_bytes(&embedding);

    db.with_write_tx(|tx| {
        tx.execute(
            r#"
            UPDATE nodes
            SET title = ?2,
                content = ?3,
                node_type = ?4,
                pinned = ?5,
                retention = ?6,
                token_estimate = ?7,
                updated_at = ?8,
                file_path = ?9,
                file_hash = ?10,
                source_kind = ?11,
                confidence = ?12,
                tags = ?13
            WHERE id = ?1
            "#,
            params![
                id,
                next_title,
                next_content,
                next_type.as_str(),
                i64::from(next_pinned),
                next_retention,
                next_tokens as i64,
                now,
                next_file_path,
                next_file_hash,
                next_source_kind,
                next_confidence,
                next_tags,
            ],
        )
        .map_err(map_sqlite_error)?;

        tx.execute("DELETE FROM vec_nodes WHERE node_id = ?1", params![id])
            .map_err(map_sqlite_error)?;
        tx.execute(
            "INSERT INTO vec_nodes (node_id, embedding) VALUES (?1, ?2)",
            params![id, embedding_bytes],
        )
        .map_err(map_sqlite_error)?;

        load_node_by_id_conn(tx, id)?
            .ok_or_else(|| DbError::QueryFailed(format!("node disappeared after update: {id}")))
    })
}

pub fn update_node_with_revision(
    db: &BrainDatabase,
    id: &str,
    patch: UpdateNodeInput,
    reason: Option<&str>,
) -> Result<(MemoryNodeRecord, bool), DbError> {
    let existing = db
        .with_conn(|conn| load_node_by_id_conn(conn, id))?
        .ok_or_else(|| DbError::QueryFailed(format!("node not found: {id}")))?;

    let next_title = patch
        .title
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| existing.title.clone());
    let next_content = patch
        .content
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| existing.content.clone());
    let next_type = patch.node_type.unwrap_or(existing.node_type);
    let next_pinned = patch.pinned.unwrap_or(existing.pinned);
    let next_file_path = match patch.file_path {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        None => existing.file_path.clone(),
    };
    let next_file_hash = match patch.file_hash {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        None => existing.file_hash.clone(),
    };
    let next_source_kind = patch
        .source_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| existing.source_kind.clone());
    let next_confidence = patch
        .confidence
        .map(|c| c.clamp(0.05, 1.0))
        .unwrap_or(existing.confidence);
    let next_tags = normalize_and_merge_tags(
        patch.tags.as_deref().unwrap_or(&existing.tags),
        &format!("{next_title} {next_content}"),
    );

    let changed = next_title != existing.title
        || next_content != existing.content
        || next_type != existing.node_type
        || next_pinned != existing.pinned
        || next_file_path != existing.file_path
        || next_file_hash != existing.file_hash
        || next_tags != existing.tags;

    if !changed {
        return Ok((existing, false));
    }

    let next_retention = if next_pinned { 1.0 } else { existing.retention };
    let next_tokens = estimate_tokens(&format!("{next_title} {next_content}"));
    let now = Utc::now().timestamp_millis();

    let embedding = db
        .embedder()
        .embed_text(&format!("{next_title}\n{next_content}"))?;
    let embedding_bytes = f32_slice_to_le_bytes(&embedding);

    let rev_reason = reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Обновление нейрона через memory_update")
        .to_string();
    let rev_id = format!("rev-{}", &Uuid::new_v4().to_string()[..8]);

    let updated = db.with_write_tx(|tx| {
        tx.execute(
            r#"
            INSERT INTO node_revisions (
                id, node_id, superseded_by_id, reason, previous_title, previous_content, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                rev_id,
                id,
                id,
                rev_reason,
                existing.title,
                existing.content,
                now,
            ],
        )
        .map_err(map_sqlite_error)?;

        tx.execute(
            r#"
            UPDATE nodes
            SET title = ?2,
                content = ?3,
                node_type = ?4,
                pinned = ?5,
                retention = ?6,
                token_estimate = ?7,
                updated_at = ?8,
                file_path = ?9,
                file_hash = ?10,
                source_kind = ?11,
                confidence = ?12,
                tags = ?13
            WHERE id = ?1
            "#,
            params![
                id,
                next_title,
                next_content,
                next_type.as_str(),
                i64::from(next_pinned),
                next_retention,
                next_tokens as i64,
                now,
                next_file_path,
                next_file_hash,
                next_source_kind,
                next_confidence,
                next_tags,
            ],
        )
        .map_err(map_sqlite_error)?;

        tx.execute("DELETE FROM vec_nodes WHERE node_id = ?1", params![id])
            .map_err(map_sqlite_error)?;
        tx.execute(
            "INSERT INTO vec_nodes (node_id, embedding) VALUES (?1, ?2)",
            params![id, embedding_bytes],
        )
        .map_err(map_sqlite_error)?;

        load_node_by_id_conn(tx, id)?
            .ok_or_else(|| DbError::QueryFailed(format!("node disappeared after update: {id}")))
    })?;

    Ok((updated, true))
}

pub fn delete_node(db: &BrainDatabase, id: &str) -> Result<(), DbError> {
    let _ = delete_node_checked(db, id)?;
    Ok(())
}

pub fn delete_node_checked(db: &BrainDatabase, id: &str) -> Result<bool, DbError> {
    db.with_conn(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        tx.execute("DELETE FROM vec_nodes WHERE node_id = ?1", params![id])
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        tx.execute("DELETE FROM fts_nodes WHERE node_id = ?1", params![id])
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let deleted = tx
            .execute("DELETE FROM nodes WHERE id = ?1", params![id])
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        tx.commit().map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(deleted > 0)
    })
}

pub fn delete_edges_between(
    db: &BrainDatabase,
    source_id: &str,
    target_id: &str,
    relation: Option<EdgeRelation>,
) -> Result<usize, DbError> {
    db.with_conn(|conn| {
        let deleted = if let Some(rel) = relation {
            conn.execute(
                "DELETE FROM edges WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3",
                params![source_id, target_id, rel.as_str()],
            )
        } else {
            conn.execute(
                "DELETE FROM edges WHERE source_id = ?1 AND target_id = ?2",
                params![source_id, target_id],
            )
        }
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(deleted)
    })
}

pub fn link_nodes(
    db: &BrainDatabase,
    source_id: &str,
    target_id: &str,
    relation: EdgeRelation,
) -> Result<MemoryEdgeRecord, DbError> {
    if source_id == target_id {
        return Err(DbError::QueryFailed("cannot link a node to itself".to_string()));
    }
    let now = Utc::now().timestamp_millis();
    db.with_conn(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let edge = insert_edge_tx(&tx, source_id, target_id, relation, 0.65, now)?
            .ok_or_else(|| DbError::QueryFailed("failed to create edge".to_string()))?;
        tx.commit().map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(edge)
    })
}

pub fn unlink_edge(
    db: &BrainDatabase,
    source_id: &str,
    target_id: &str,
    relation: EdgeRelation,
) -> Result<(), DbError> {
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM edges WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3",
            params![source_id, target_id, relation.as_str()],
        )
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(())
    })
}

pub fn reinforce_nodes(
    db: &BrainDatabase,
    node_ids: &[String],
    boost: f64,
) -> Result<Vec<MemoryNodeRecord>, DbError> {
    if node_ids.is_empty() {
        return Ok(Vec::new());
    }
    let now = Utc::now().timestamp_millis();
    db.with_conn(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        let mut updated = Vec::new();
        for id in node_ids {
            if let Some(node) = load_node_by_id_conn(&tx, id)? {
                let next_strength = reinforce_strength(node.strength, boost);
                let next_type = if node.node_type == NodeType::Archive {
                    NodeType::Semantic
                } else {
                    node.node_type
                };
                tx.execute(
                    r#"
                    UPDATE nodes
                    SET strength = ?2,
                        retention = 1.0,
                        node_type = ?3,
                        access_count = access_count + 1,
                        last_accessed_at = ?4,
                        updated_at = ?4
                    WHERE id = ?1
                    "#,
                    params![id, next_strength, next_type.as_str(), now],
                )
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;

                if let Some(refreshed) = load_node_by_id_conn(&tx, id)? {
                    updated.push(refreshed);
                }
            }
        }

        let id_set: HashSet<&str> = node_ids.iter().map(String::as_str).collect();
        let all_edges = load_all_edges_conn(&tx)?;
        for edge in all_edges {
            let touches_src = id_set.contains(edge.source_id.as_str());
            let touches_dst = id_set.contains(edge.target_id.as_str());
            if touches_src || touches_dst {
                let delta = if touches_src && touches_dst { 0.12 } else { 0.06 };
                let next_w = reinforce_synapse_weight(edge.weight, delta);
                tx.execute(
                    r#"
                    UPDATE edges
                    SET weight = ?4, fire_count = fire_count + 1, last_fired_at = ?5
                    WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3
                    "#,
                    params![
                        edge.source_id,
                        edge.target_id,
                        edge.relation.as_str(),
                        next_w,
                        now
                    ],
                )
                .map_err(|e| DbError::QueryFailed(e.to_string()))?;
            }
        }

        tx.commit().map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(updated)
    })
}

pub fn simulate_forgetting(
    db: &BrainDatabase,
    idle_days: f64,
) -> Result<Vec<MemoryNodeRecord>, DbError> {
    let clamped_days = idle_days.clamp(0.0, 90.0);
    db.with_conn(|conn| {
        let nodes = load_all_nodes_conn(conn)?;
        let tx = conn
            .transaction()
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        for node in &nodes {
            let next_retention = if node.pinned {
                1.0
            } else {
                compute_ebbinghaus_retention(1.0, clamped_days, node.strength, false)
            };
            tx.execute(
                "UPDATE nodes SET retention = ?2 WHERE id = ?1",
                params![node.id, (next_retention * 1000.0).round() / 1000.0],
            )
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;
        }

        tx.commit().map_err(|e| DbError::QueryFailed(e.to_string()))?;
        load_all_nodes_conn(conn)
    })
}

/// Hybrid search: Vector KNN (`vec_nodes`) + FTS5 BM25 (`fts_nodes`) combined via
/// Reciprocal Rank Fusion (RRF), followed by 1–2 hop weighted traversal over `edges`.
pub fn hybrid_recall(
    db: &BrainDatabase,
    query: &str,
    limit: usize,
    min_retention: f64,
) -> Result<RecallResult, DbError> {
    hybrid_recall_with_options(db, query, limit, min_retention, None, None)
}

/// Extended hybrid recall supporting working focus/task tags and project-grounded freshness checks.
pub fn hybrid_recall_with_options(
    db: &BrainDatabase,
    query: &str,
    limit: usize,
    min_retention: f64,
    focus_tags: Option<&[String]>,
    project_root: Option<&Path>,
) -> Result<RecallResult, DbError> {
    let cleaned = query.trim();
    if cleaned.is_empty() {
        return Ok(RecallResult {
            query: String::new(),
            matched_node_ids: Vec::new(),
            activated_edge_keys: Vec::new(),
            estimated_tokens_saved: 0,
            hits: Vec::new(),
        });
    }

    let max_results = limit.clamp(1, 20);
    let normalized_focus: Vec<String> = focus_tags
        .unwrap_or(&[])
        .iter()
        .flat_map(|raw| raw.split(|c: char| c == ',' || c.is_whitespace()))
        .map(|s| s.trim().trim_start_matches('#').to_lowercase())
        .filter(|s| s.chars().count() >= 2)
        .collect();

    let embed_input = if normalized_focus.is_empty() {
        cleaned.to_string()
    } else {
        format!("{cleaned} {}", normalized_focus.join(" "))
    };
    let query_vec = db.embedder().embed_text(&embed_input)?;
    let query_bytes = f32_slice_to_le_bytes(&query_vec);
    let fts_expr = build_fts_query(&embed_input);
    let now = Utc::now().timestamp_millis();

    let (mut hits, matched_node_ids, activated_edge_keys, estimated_tokens_saved) =
        db.with_conn(|conn| {
            let all_nodes = load_all_nodes_conn(conn)?;
            let node_map: HashMap<String, MemoryNodeRecord> =
                all_nodes.into_iter().map(|n| (n.id.clone(), n)).collect();
            let all_edges = load_all_edges_conn(conn)?;

            // Track nodes superseded by a `contradicts` edge (`newer -> older [contradicts]`)
            let superseded_ids: HashSet<&str> = all_edges
                .iter()
                .filter(|e| e.relation == EdgeRelation::Contradicts)
                .map(|e| e.target_id.as_str())
                .collect();

            let vec_hits = vector_knn_conn(conn, &query_bytes, max_results * 3)?;
            let fts_hits = if fts_expr.is_empty() {
                Vec::new()
            } else {
                fts_search_conn(conn, &fts_expr, max_results * 3)?
            };

            let mut vec_ranks: HashMap<String, usize> = HashMap::new();
            for (idx, (id, _dist)) in vec_hits.iter().enumerate() {
                vec_ranks.entry(id.clone()).or_insert(idx);
            }

            let mut fts_ranks: HashMap<String, usize> = HashMap::new();
            for (idx, id) in fts_hits.iter().enumerate() {
                fts_ranks.entry(id.clone()).or_insert(idx);
            }

            let lower_q = cleaned.to_lowercase();
            let query_terms = extract_query_terms(cleaned);
            let mut candidate_scores: HashMap<String, f64> = HashMap::new();

            for (id, node) in &node_map {
                if node.retention < min_retention {
                    continue;
                }
                let rrf = compute_rrf_score(
                    &[vec_ranks.get(id).copied(), fts_ranks.get(id).copied()],
                    RRF_K,
                );
                let title_lower = node.title.to_lowercase();
                let content_lower = node.content.to_lowercase();
                let tags_lower = node.tags.to_lowercase();
                let path_lower = node
                    .file_path
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase();

                let exact_bonus = if title_lower.contains(&lower_q) {
                    0.036
                } else if content_lower.contains(&lower_q) {
                    0.015
                } else {
                    0.0
                };

                let term_bonus = if query_terms.is_empty() {
                    0.0
                } else {
                    let total = query_terms.len() as f64;
                    let title_hits = query_terms
                        .iter()
                        .filter(|t| contains_word_or_prefix(&title_lower, t))
                        .count() as f64;
                    let content_hits = query_terms
                        .iter()
                        .filter(|t| contains_word_or_prefix(&content_lower, t))
                        .count() as f64;
                    let tag_hits = query_terms
                        .iter()
                        .filter(|t| tags_lower.contains(t.as_str()) || path_lower.contains(t.as_str()))
                        .count() as f64;
                    (title_hits / total) * 0.024
                        + (content_hits / total) * 0.014
                        + (tag_hits / total) * 0.012
                };

                let focus_bonus = if normalized_focus.is_empty() {
                    0.0
                } else {
                    let focus_matches = normalized_focus
                        .iter()
                        .filter(|tag| {
                            tags_lower.contains(tag.as_str())
                                || title_lower.contains(tag.as_str())
                                || path_lower.contains(tag.as_str())
                                || content_lower.contains(&format!("#{tag}"))
                        })
                        .count() as f64;
                    (focus_matches * 0.016).min(0.048)
                };

                let lexical_bonus = exact_bonus + term_bonus + focus_bonus;
                let mut base = (rrf + lexical_bonus) * (0.4 + 0.6 * node.retention);
                if superseded_ids.contains(id.as_str()) {
                    base *= 0.80;
                }
                if rrf > 0.0 || lexical_bonus > 0.0 {
                    candidate_scores.insert(id.clone(), base);
                }
            }

            let mut degree_map: HashMap<&str, usize> = HashMap::new();
            for edge in &all_edges {
                if edge.weight >= MIN_TRAVERSAL_WEIGHT {
                    *degree_map.entry(edge.source_id.as_str()).or_insert(0) += 1;
                    *degree_map.entry(edge.target_id.as_str()).or_insert(0) += 1;
                }
            }

            let mut seed_sorted: Vec<(String, f64)> = candidate_scores.clone().into_iter().collect();
            seed_sorted.sort_by(|a, b| b.1.total_cmp(&a.1));
            seed_sorted.truncate(max_results);

            let seed_ids: HashSet<String> =
                seed_sorted.iter().map(|(id, _)| id.clone()).collect();
            let max_seed_score = seed_sorted.first().map(|(_, s)| *s).unwrap_or(0.0);

            let mut hop_map: HashMap<String, u8> =
                seed_sorted.iter().map(|(id, _)| (id.clone(), 0)).collect();
            let mut activated_edge_keys: Vec<String> = Vec::new();
            let mut frontier: Vec<(String, f64)> = seed_sorted.clone();
            let mut best_graph_bonus: HashMap<String, f64> = HashMap::new();

            for hop in 1_u8..=2 {
                let mut next_frontier: Vec<(String, f64)> = Vec::new();
                let mut expanded_this_hop: HashSet<String> = HashSet::new();
                for (src_id, src_score) in &frontier {
                    for edge in &all_edges {
                        if edge.weight < MIN_TRAVERSAL_WEIGHT {
                            continue;
                        }
                        let neighbor_id = if &edge.source_id == src_id {
                            &edge.target_id
                        } else if &edge.target_id == src_id {
                            &edge.source_id
                        } else {
                            continue;
                        };

                        if let Some(neighbor_node) = node_map.get(neighbor_id) {
                            if neighbor_node.retention < min_retention {
                                continue;
                            }
                            let is_seed = seed_ids.contains(neighbor_id);
                            if hop == 2 && is_seed {
                                continue;
                            }

                            let deg =
                                (*degree_map.get(neighbor_id.as_str()).unwrap_or(&1)).max(1) as f64;
                            let hub_damp = 1.0 / (1.0 + 0.45 * (deg - 1.0)).sqrt();
                            let hop_decay = if hop == 1 { 0.45 } else { 0.18 };
                            let propagated = src_score * edge.weight * hop_decay * hub_damp;

                            let edge_key = format!("{}->{}", edge.source_id, edge.target_id);
                            if !activated_edge_keys.contains(&edge_key) {
                                activated_edge_keys.push(edge_key);
                            }

                            let prev_best = best_graph_bonus.get(neighbor_id).copied().unwrap_or(0.0);
                            if propagated > prev_best {
                                best_graph_bonus.insert(neighbor_id.clone(), propagated);
                            }
                            hop_map.entry(neighbor_id.clone()).or_insert(hop);
                            if hop == 1 && !is_seed && expanded_this_hop.insert(neighbor_id.clone())
                            {
                                next_frontier.push((neighbor_id.clone(), propagated));
                            }
                        }
                    }
                }
                frontier = next_frontier;
            }

            for (id, graph_bonus) in best_graph_bonus {
                if let Some(base) = candidate_scores.get_mut(&id) {
                    *base += graph_bonus.min(*base * 0.12);
                } else {
                    let capped = graph_bonus.min(max_seed_score * 0.65);
                    if capped > 0.0 {
                        candidate_scores.insert(id, capped);
                    }
                }
            }

            let mut ranked: Vec<(String, f64)> = candidate_scores.into_iter().collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
            ranked.truncate(max_results);

            let mut hits = Vec::with_capacity(ranked.len());
            let mut matched_node_ids = Vec::with_capacity(ranked.len());
            let mut estimated_tokens_saved = 0_u64;

            for (id, score) in ranked {
                if let Some(mut node) = node_map.get(&id).cloned() {
                    node.access_count += 1;
                    node.last_accessed_at = now;
                    estimated_tokens_saved += node.token_estimate;
                    matched_node_ids.push(id.clone());

                    let stale_status = evaluate_node_file_status(&node, project_root)
                        .filter(|s| *s != "fresh")
                        .map(ToString::to_string);
                    let hop = hop_map.get(&id).copied().unwrap_or(0);
                    hits.push(RecallHit {
                        node,
                        score,
                        hop,
                        stale_status,
                    });
                }
            }

            Ok((hits, matched_node_ids, activated_edge_keys, estimated_tokens_saved))
        })?;

    if !matched_node_ids.is_empty() {
        db.with_write_tx(|tx| {
            for id in &matched_node_ids {
                tx.execute(
                    "UPDATE nodes SET access_count = access_count + 1, last_accessed_at = ?2 WHERE id = ?1",
                    params![id, now],
                )
                .map_err(map_sqlite_error)?;
            }
            let prev_saved = get_meta_u64(tx, "tokens_saved")?.unwrap_or(0);
            let prev_recalls = get_meta_u64(tx, "recalls_count")?.unwrap_or(0);
            set_meta_u64(tx, "tokens_saved", prev_saved + estimated_tokens_saved)?;
            set_meta_u64(tx, "recalls_count", prev_recalls + 1)?;
            Ok(())
        })?;
    }

    // Re-sync access_count only wasn't modified above; ensure hits reflect incremented count
    let _ = &mut hits;

    Ok(RecallResult {
        query: cleaned.to_string(),
        matched_node_ids,
        activated_edge_keys,
        estimated_tokens_saved,
        hits,
    })
}

pub(crate) fn load_all_nodes_conn(conn: &Connection) -> Result<Vec<MemoryNodeRecord>, DbError> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT id, title, content, node_type, pinned, strength, retention,
                   access_count, token_estimate, created_at, last_accessed_at, updated_at,
                   file_path, file_hash, source_kind, confidence, tags
            FROM nodes
            ORDER BY created_at ASC
            "#,
        )
        .map_err(map_sqlite_error)?;

    let rows = stmt
        .query_map([], row_to_node)
        .map_err(map_sqlite_error)?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(map_sqlite_error)?);
    }
    Ok(out)
}

pub(crate) fn load_node_by_id_conn(
    conn: &Connection,
    id: &str,
) -> Result<Option<MemoryNodeRecord>, DbError> {
    conn.query_row(
        r#"
        SELECT id, title, content, node_type, pinned, strength, retention,
               access_count, token_estimate, created_at, last_accessed_at, updated_at,
               file_path, file_hash, source_kind, confidence, tags
        FROM nodes
        WHERE id = ?1
        "#,
        params![id],
        row_to_node,
    )
    .optional()
    .map_err(map_sqlite_error)
}

pub(crate) fn load_all_edges_conn(conn: &Connection) -> Result<Vec<MemoryEdgeRecord>, DbError> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT source_id, target_id, relation, weight, fire_count, last_fired_at
            FROM edges
            "#,
        )
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    let rows = stmt
        .query_map([], |row| {
            let rel_str: String = row.get(2)?;
            let relation = EdgeRelation::from_db(&rel_str)
                .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
            Ok(MemoryEdgeRecord {
                source_id: row.get(0)?,
                target_id: row.get(1)?,
                relation,
                weight: row.get(3)?,
                fire_count: row.get::<_, i64>(4)?.max(0) as u64,
                last_fired_at: row.get(5)?,
            })
        })
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| DbError::QueryFailed(e.to_string()))?);
    }
    Ok(out)
}

fn row_to_node(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryNodeRecord> {
    let type_str: String = row.get(3)?;
    let node_type = NodeType::from_db(&type_str)
        .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
    let pinned_int: i64 = row.get(4)?;
    Ok(MemoryNodeRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        content: row.get(2)?,
        node_type,
        pinned: pinned_int != 0,
        strength: row.get(5)?,
        retention: row.get(6)?,
        access_count: row.get::<_, i64>(7)?.max(0) as u64,
        token_estimate: row.get::<_, i64>(8)?.max(0) as u64,
        created_at: row.get(9)?,
        last_accessed_at: row.get(10)?,
        updated_at: row.get(11)?,
        file_path: row.get::<_, Option<String>>(12).unwrap_or(None),
        file_hash: row.get::<_, Option<String>>(13).unwrap_or(None),
        source_kind: row
            .get::<_, Option<String>>(14)
            .ok()
            .flatten()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "manual".to_string()),
        confidence: row.get::<_, Option<f64>>(15).ok().flatten().unwrap_or(1.0),
        tags: row
            .get::<_, Option<String>>(16)
            .ok()
            .flatten()
            .unwrap_or_default(),
    })
}

fn vector_knn_conn(
    conn: &Connection,
    embedding_bytes: &[u8],
    k: usize,
) -> Result<Vec<(String, f64)>, DbError> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT node_id, distance
            FROM vec_nodes
            WHERE embedding MATCH ?1
              AND k = ?2
            ORDER BY distance
            "#,
        )
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    let rows = stmt
        .query_map(params![embedding_bytes, k as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?))
        })
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| DbError::QueryFailed(e.to_string()))?);
    }
    Ok(out)
}

fn fts_search_conn(
    conn: &Connection,
    fts_query: &str,
    limit: usize,
) -> Result<Vec<String>, DbError> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT node_id
            FROM fts_nodes
            WHERE fts_nodes MATCH ?1
            ORDER BY bm25(fts_nodes, 0.0, 2.5, 1.0)
            LIMIT ?2
            "#,
        )
        .map_err(map_sqlite_error)?;

    let rows = stmt
        .query_map(params![fts_query, limit as i64], |row| row.get::<_, String>(0))
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| DbError::QueryFailed(e.to_string()))?);
    }
    Ok(out)
}

fn extract_query_terms(raw: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    for ident in raw.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let lower = ident.to_lowercase();
        if lower.chars().count() >= 2 && !crate::brain::embedder::is_stopword(&lower) {
            if seen.insert(lower.clone()) {
                terms.push(lower);
            }
        }
        for sub in crate::brain::embedder::split_identifier_parts(ident) {
            let sub_lower = sub.to_lowercase();
            if sub_lower.chars().count() >= 2
                && !crate::brain::embedder::is_stopword(&sub_lower)
                && seen.insert(sub_lower.clone())
            {
                terms.push(sub_lower);
            }
        }
    }
    terms
}

fn build_fts_query(raw: &str) -> String {
    let mut clauses: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut fallback: Vec<String> = Vec::new();

    for ident in raw.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let clean = ident.replace('"', "");
        let char_len = clean.chars().count();
        if char_len < 2 {
            continue;
        }
        let lower = clean.to_lowercase();
        if !crate::brain::embedder::is_stopword(&lower) {
            if seen.insert(lower.clone()) {
                let clause = if char_len == 2 {
                    format!("\"{clean}\"")
                } else {
                    format!("\"{clean}\"*")
                };
                clauses.push(clause);
            }
            for sub in crate::brain::embedder::split_identifier_parts(&clean) {
                let sub_len = sub.chars().count();
                let sub_lower = sub.to_lowercase();
                if sub_len >= 2
                    && !crate::brain::embedder::is_stopword(&sub_lower)
                    && seen.insert(sub_lower)
                {
                    let clause = if sub_len == 2 {
                        format!("\"{sub}\"")
                    } else {
                        format!("\"{sub}\"*")
                    };
                    clauses.push(clause);
                }
            }
        } else {
            fallback.push(format!("\"{clean}\""));
        }
    }

    if clauses.is_empty() {
        fallback.join(" OR ")
    } else {
        clauses.join(" OR ")
    }
}

pub(crate) fn insert_edge_tx(
    conn: &Connection,
    source_id: &str,
    target_id: &str,
    relation: EdgeRelation,
    weight: f64,
    now: i64,
) -> Result<Option<MemoryEdgeRecord>, DbError> {
    if source_id == target_id {
        return Ok(None);
    }

    // Check both directions (source->target and target->source) so identical edges
    // between the same pair of nodes are never duplicated; update max weight instead.
    let existing: Option<(String, String, f64, i64)> = conn
        .query_row(
            r#"
            SELECT source_id, target_id, weight, fire_count
            FROM edges
            WHERE relation = ?3
              AND ((source_id = ?1 AND target_id = ?2)
                OR (source_id = ?2 AND target_id = ?1))
            ORDER BY CASE WHEN source_id = ?1 AND target_id = ?2 THEN 0 ELSE 1 END,
                     weight DESC
            LIMIT 1
            "#,
            params![source_id, target_id, relation.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    if let Some((ex_src, ex_dst, ex_weight, ex_fires)) = existing {
        let next_weight = ex_weight.max(weight);
        let next_fires = ex_fires.saturating_add(1);
        conn.execute(
            r#"
            UPDATE edges
            SET weight = ?4,
                fire_count = ?5,
                last_fired_at = ?6
            WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3
            "#,
            params![ex_src, ex_dst, relation.as_str(), next_weight, next_fires, now],
        )
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        return Ok(Some(MemoryEdgeRecord {
            source_id: ex_src,
            target_id: ex_dst,
            relation,
            weight: next_weight,
            fire_count: next_fires.max(0) as u64,
            last_fired_at: now,
        }));
    }

    conn.execute(
        r#"
        INSERT INTO edges (source_id, target_id, relation, weight, fire_count, last_fired_at)
        VALUES (?1, ?2, ?3, ?4, 1, ?5)
        "#,
        params![source_id, target_id, relation.as_str(), weight, now],
    )
    .map_err(|e| DbError::QueryFailed(e.to_string()))?;

    Ok(Some(MemoryEdgeRecord {
        source_id: source_id.to_string(),
        target_id: target_id.to_string(),
        relation,
        weight,
        fire_count: 1,
        last_fired_at: now,
    }))
}

fn tokenize_terms(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|t| t.chars().count() >= 3)
        .map(ToString::to_string)
        .collect()
}

fn lexical_topic_overlap(a: &str, b: &str) -> f64 {
    let ta = tokenize_terms(a);
    let tb = tokenize_terms(b);
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter = ta.intersection(&tb).count() as f64;
    let union = ta.union(&tb).count() as f64;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

fn auto_link_term_score(a: &str, b: &str) -> (f64, usize) {
    let ta = tokenize_terms(a);
    let tb = tokenize_terms(b);
    if ta.is_empty() || tb.is_empty() {
        return (0.0, 0);
    }
    let inter = ta.intersection(&tb).count();
    let min_len = ta.len().min(tb.len()) as f64;
    let sum_len = (ta.len() + tb.len()) as f64;
    let dice = (2.0 * inter as f64) / sum_len;
    let overlap = (inter as f64) / min_len;
    ((dice * 0.5 + overlap * 0.5).clamp(0.0, 1.0), inter)
}

/// Joins ASCII thousands-separated integers like `80,000` -> `80000` so they are
/// never split into separate tokens (`80` and `000`).
fn normalize_thousands_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for i in 0..chars.len() {
        let c = chars[i];
        if c == ',' {
            let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
            let next_three_digits = i + 3 < chars.len()
                && chars[i + 1].is_ascii_digit()
                && chars[i + 2].is_ascii_digit()
                && chars[i + 3].is_ascii_digit()
                && !chars.get(i + 4).is_some_and(|n| n.is_ascii_digit());
            if prev_digit && next_three_digits {
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn canonical_param_keyword(raw: &str) -> Option<&'static str> {
    let tok = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
    if tok.is_empty() {
        return None;
    }
    match tok {
        "port" | "порт" | "порту" | "порта" => Some("port"),
        "timeout" | "lock_timeout" | "таймаут" => Some("timeout"),
        "interval" | "autosave_interval" | "интервал" => Some("interval"),
        "ttl" => Some("ttl"),
        "limit" | "max" | "cap" | "лимит" | "потолок" | "ограничение" => Some("limit"),
        "cooldown" | "delay" | "задержка" | "кулдаун" => Some("cooldown"),
        "version" | "ver" | "версия" => Some("version"),
        "workers" | "threads" | "воркеров" | "потоков" => Some("concurrency"),
        "retries" | "retry" | "попыток" => Some("retries"),
        "processedreceipts" | "receipts" => Some("receipts"),
        _ => None,
    }
}

fn parse_numeric_token(raw: &str) -> Option<String> {
    let stripped = raw.trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '`' | '"' | '\'' | '.'));
    let digits: String = stripped
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() || !(2..=7).contains(&digits.len()) {
        return None;
    }
    let rest = &stripped[digits.len()..];
    if rest.is_empty()
        || matches!(
            rest,
            "s" | "ms" | "sec" | "m" | "min" | "h" | "с" | "мс" | "сек" | "мин" | "ч" | "mb" | "gb" | "kb" | "px"
        )
    {
        Some(digits)
    } else {
        None
    }
}

/// Extracts `(parameter_anchor, numeric_value)` pairs from explicit `KEY = NUM`, `KEY: NUM`,
/// or `<param_keyword> NUM` expressions so unrelated game/config numbers never collide.
fn extract_keyed_numeric_params(text: &str) -> Vec<(String, String)> {
    let normalized = normalize_thousands_commas(&text.to_lowercase());
    let words: Vec<&str> = normalized
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '`'))
        .filter(|w| !w.is_empty())
        .collect();

    let mut params_out: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    for i in 0..words.len() {
        let w = words[i];
        // Pattern 1: `key=123` or `key:123` (skip bare `=` / `:` so Pattern 2 handles spaced assignments)
        if w != "=" && w != ":" {
            if let Some((lhs, rhs)) = w.split_once('=').or_else(|| w.split_once(':')) {
                let key_clean = lhs.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
                if key_clean.chars().count() >= 2 {
                    if let Some(num) = parse_numeric_token(rhs) {
                        let key = canonical_param_keyword(key_clean)
                            .map(ToString::to_string)
                            .unwrap_or_else(|| key_clean.to_string());
                        if seen.insert((key.clone(), num.clone())) {
                            params_out.push((key, num));
                        }
                    }
                }
                continue;
            }
        }

        // Pattern 2: `KEY = 123` (3-token assignment)
        if (w == "=" || w == ":") && i > 0 && i + 1 < words.len() {
            let key_clean = words[i - 1].trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
            if key_clean.chars().count() >= 2 {
                if let Some(num) = parse_numeric_token(words[i + 1]) {
                    let key = canonical_param_keyword(key_clean)
                        .map(ToString::to_string)
                        .unwrap_or_else(|| key_clean.to_string());
                    if seen.insert((key.clone(), num.clone())) {
                        params_out.push((key, num));
                    }
                }
            }
            continue;
        }

        // Pattern 3: `<keyword> <number>` (e.g. `порт 3000`, `port 8080`, `timeout 15`)
        if let Some(canon_key) = canonical_param_keyword(w) {
            if let Some(next_word) = words.get(i + 1) {
                if let Some(num) = parse_numeric_token(next_word) {
                    let key = canon_key.to_string();
                    if seen.insert((key.clone(), num.clone())) {
                        params_out.push((key, num));
                    }
                }
            }
        }
    }

    params_out
}

fn detect_conflict(
    new_node: &MemoryNodeRecord,
    existing: &MemoryNodeRecord,
    similarity: f64,
) -> Option<(String, String)> {
    if similarity < 0.28 {
        return None;
    }

    let new_text = format!("{} {}", new_node.title, new_node.content).to_lowercase();
    let old_text = format!("{} {}", existing.title, existing.content).to_lowercase();

    // 1. Explicit replacement / deprecation / negation cues on related topic
    // Guard against episodic bugfix statements like "no longer crashes" or "больше не падает"
    let bugfix_only_cues = [
        "no longer crash",
        "no longer fail",
        "no longer freeze",
        "no longer hang",
        "больше не падает",
        "больше не ломает",
        "больше не зависает",
    ];
    let is_bugfix_negation = new_node.node_type == NodeType::Episodic
        && bugfix_only_cues.iter().any(|c| new_text.contains(c));

    let replacement_cues = [
        "отказались",
        "заменили",
        "вместо",
        "устарел",
        "перешли на",
        "больше не",
        "не использовать",
        "запрещено",
        "deprecated",
        "replaced",
        "instead of",
        "switched from",
        "migrated from",
        "no longer",
        "contradict",
    ];
    if !is_bugfix_negation {
        if let Some(cue) = replacement_cues.iter().find(|c| new_text.contains(*c)) {
            return Some((
                format!("Обновление правила/решения («{cue}») по теме «{}»", existing.title),
                "high".to_string(),
            ));
        }
    }

    // 2. Conflicting mutually exclusive status/technology pairs on overlapping topic
    let opposing_pairs: &[(&[&str], &[&str], &str)] = &[
        (&["postgresql", "postgres"], &["sqlite"], "Смена СУБД (PostgreSQL vs SQLite)"),
        (&["rest", "rest api"], &["graphql", "grpc", "trpc"], "Смена протокола API"),
        (&["docker", "контейнер"], &["локально", "embedded", "native"], "Смена среды запуска"),
        (&["включён", "включен", "enabled", "разрешено", "allow"], &["отключён", "отключен", "disabled", "запрещено", "deny"], "Изменение статуса/политики"),
        (&["react", "vue"], &["svelte"], "Смена UI-фреймворка"),
        (&["npm"], &["pnpm", "yarn", "bun"], "Смена пакетного менеджера"),
        (&["jwt"], &["session cookie", "cookie session"], "Смена механизма сессий"),
        (&["redis"], &["in-memory", "lru cache"], "Смена стратегии кэширования"),
        (&["electron"], &["tauri"], "Смена desktop-рантайма"),
    ];

    for (group_a, group_b, label) in opposing_pairs {
        let new_a = group_a.iter().any(|t| new_text.contains(t));
        let new_b = group_b.iter().any(|t| new_text.contains(t));
        let old_a = group_a.iter().any(|t| old_text.contains(t));
        let old_b = group_b.iter().any(|t| old_text.contains(t));
        if (new_a && old_b && !old_a) || (new_b && old_a && !old_b) {
            return Some((
                format!("{label} относительно «{}»", existing.title),
                "high".to_string(),
            ));
        }
    }

    // 3. Keyed numeric parameter / port change on highly related nodes
    let new_params = extract_keyed_numeric_params(&new_text);
    let old_params = extract_keyed_numeric_params(&old_text);
    if similarity >= 0.42 && !new_params.is_empty() && !old_params.is_empty() {
        let mut diffs: Vec<(String, String, String)> = Vec::new();
        for (k_new, v_new) in &new_params {
            for (k_old, v_old) in &old_params {
                if k_new == k_old && v_new != v_old {
                    // Only report if the new value wasn't already present under that key in old_params
                    let already_in_old = old_params.iter().any(|(k, v)| k == k_new && v == v_new);
                    if !already_in_old {
                        diffs.push((k_new.clone(), v_old.clone(), v_new.clone()));
                    }
                }
            }
        }
        if !diffs.is_empty() {
            let old_summary: Vec<String> = diffs.iter().map(|(k, o, _)| format!("{k}={o}")).collect();
            let new_summary: Vec<String> = diffs.iter().map(|(k, _, n)| format!("{k}={n}")).collect();
            return Some((
                format!(
                    "Изменение числового параметра/порта ({} → {}) в теме «{}»",
                    old_summary.join(", "),
                    new_summary.join(", "),
                    existing.title
                ),
                "medium".to_string(),
            ));
        }
    }

    None
}

fn infer_edge_relation(
    new_node: &MemoryNodeRecord,
    existing: &MemoryNodeRecord,
) -> (EdgeRelation, String) {
    let text = format!("{} {}", new_node.title, new_node.content).to_lowercase();

    let fix_cues = [
        "fix", "fixed", "fixes", "bugfix", "hotfix", "patch", "workaround", "resolved",
        "исправ", "почин", "фикс", "баг", "ошибк", "устран", "решен",
    ];
    if existing.node_type != NodeType::Episodic && fix_cues.iter().any(|c| text.contains(c)) {
        return (
            EdgeRelation::Fixes,
            format!("Исправление / решение для «{}»", existing.title),
        );
    }

    let depends_cues = [
        "depends on", "requires", "using", "uses ", "powered by", "built with", "based on",
        "зависит", "требует", "использует", "подключен", "на базе", "опирается",
    ];
    if depends_cues.iter().any(|c| text.contains(c)) {
        return (
            EdgeRelation::DependsOn,
            format!("Зависимость / стек с «{}»", existing.title),
        );
    }

    let part_cues = [
        "part of", "submodule", "module", "component", "endpoint", "section", "sub-system",
        "часть", "модуль", "компонент", "подсистема", "раздел", "входит в",
    ];
    if part_cues.iter().any(|c| text.contains(c))
        || (new_node.node_type != NodeType::Core && existing.node_type == NodeType::Core)
    {
        return (
            EdgeRelation::PartOf,
            format!("Элемент / подсистема «{}»", existing.title),
        );
    }

    (
        EdgeRelation::RelatesTo,
        format!("Семантическая близость с «{}»", existing.title),
    )
}

fn get_meta_u64(conn: &Connection, key: &str) -> Result<Option<u64>, DbError> {
    let val: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| DbError::QueryFailed(e.to_string()))?;
    Ok(val.and_then(|s| s.parse::<u64>().ok()))
}

fn set_meta_u64(conn: &Connection, key: &str, value: u64) -> Result<(), DbError> {
    conn.execute(
        r#"
        INSERT INTO meta (key, value) VALUES (?1, ?2)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value
        "#,
        params![key, value.to_string()],
    )
    .map_err(map_sqlite_error)?;
    Ok(())
}

fn contains_word_or_prefix(haystack: &str, term: &str) -> bool {
    if term.chars().count() < 3 {
        return haystack.contains(term);
    }
    haystack
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| word == term || word.starts_with(term))
}

pub fn normalize_and_merge_tags(explicit_tags: &str, text: &str) -> String {
    let mut tags: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for raw in explicit_tags.split(|c: char| c == ',' || c.is_whitespace()) {
        let clean = raw.trim().trim_start_matches('#').to_lowercase();
        if clean.chars().count() >= 2 && seen.insert(clean.clone()) {
            tags.push(clean);
        }
    }

    for raw_word in text.split_whitespace() {
        if let Some(rest) = raw_word.strip_prefix('#') {
            let clean: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            let lower = clean.to_lowercase();
            if lower.chars().count() >= 2 && seen.insert(lower.clone()) {
                tags.push(lower);
            }
        }
    }

    tags.join(",")
}

/// Computes a fast, deterministic 128-bit content hash (`<len>:<fnv1a_a><fnv1a_b>`)
/// for detecting whether a bound project file changed on disk.
pub fn compute_file_hash(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(compute_bytes_hash(&bytes))
}

pub fn compute_bytes_hash(bytes: &[u8]) -> String {
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x84222325cbf29ce4;
    for (idx, &b) in bytes.iter().enumerate() {
        h1 ^= u64::from(b);
        h1 = h1.wrapping_mul(0x100000001b3);
        h2 ^= u64::from(b.wrapping_add((idx as u8).wrapping_mul(31)));
        h2 = h2.wrapping_mul(0x100000001b3);
    }
    format!("{:x}:{:016x}{:016x}", bytes.len(), h1, h2)
}

pub fn resolve_bound_file_path(file_path: &str, project_root: Option<&Path>) -> PathBuf {
    let candidate = Path::new(file_path);
    if candidate.is_absolute() {
        candidate.to_path_buf()
    } else if let Some(root) = project_root {
        root.join(candidate)
    } else {
        candidate.to_path_buf()
    }
}

pub fn evaluate_node_file_status(
    node: &MemoryNodeRecord,
    project_root: Option<&Path>,
) -> Option<&'static str> {
    let fp = node.file_path.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    let resolved = resolve_bound_file_path(fp, project_root);
    if !resolved.exists() {
        // Only report missing if it was an absolute path or we actually have a project_root to resolve relative paths
        if Path::new(fp).is_absolute() || project_root.is_some() {
            return Some("missing");
        }
        return None;
    }

    let Some(current_hash) = compute_file_hash(&resolved) else {
        return Some("missing");
    };
    match node.file_hash.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(stored) if stored == current_hash => Some("fresh"),
        _ => Some("stale"),
    }
}

pub fn check_stale_files(
    db: &BrainDatabase,
    project_root: Option<&Path>,
) -> Result<Vec<StaleFileEntry>, DbError> {
    let nodes = db.with_conn(|conn| load_all_nodes_conn(conn))?;
    let mut entries = Vec::new();
    for node in nodes {
        let Some(fp) = node.file_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let resolved = resolve_bound_file_path(fp, project_root);
        let status = evaluate_node_file_status(&node, project_root);
        match status {
            Some("stale") => {
                let current_hash = compute_file_hash(&resolved);
                entries.push(StaleFileEntry {
                    node_id: node.id,
                    node_title: node.title,
                    node_type: node.node_type,
                    file_path: fp.to_string(),
                    status: "stale".to_string(),
                    stored_hash: node.file_hash,
                    current_hash,
                });
            }
            Some("missing") => {
                entries.push(StaleFileEntry {
                    node_id: node.id,
                    node_title: node.title,
                    node_type: node.node_type,
                    file_path: fp.to_string(),
                    status: "missing".to_string(),
                    stored_hash: node.file_hash,
                    current_hash: None,
                });
            }
            _ => {}
        }
    }
    Ok(entries)
}

pub fn compute_brain_health(
    db: &BrainDatabase,
    project_root: Option<&Path>,
    snapshots_count: usize,
) -> Result<BrainHealthReport, DbError> {
    let (nodes, edges, tokens_saved, recalls_count) = db.with_conn(|conn| {
        let nodes = load_all_nodes_conn(conn)?;
        let edges = load_all_edges_conn(conn)?;
        let tokens_saved = get_meta_u64(conn, "tokens_saved")?.unwrap_or(0);
        let recalls_count = get_meta_u64(conn, "recalls_count")?.unwrap_or(0);
        Ok((nodes, edges, tokens_saved, recalls_count))
    })?;

    let mut active_nodes = 0_usize;
    let mut archived_nodes = 0_usize;
    let mut pinned_nodes = 0_usize;
    let mut at_risk_nodes = 0_usize;
    let mut grounded_nodes = 0_usize;
    let mut retention_sum = 0.0_f64;

    for node in &nodes {
        retention_sum += node.retention;
        if node.pinned {
            pinned_nodes += 1;
        }
        if node.file_path.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            grounded_nodes += 1;
        }
        if node.node_type == NodeType::Archive {
            archived_nodes += 1;
        } else {
            active_nodes += 1;
            if !node.pinned
                && node.node_type != NodeType::Core
                && node.retention < AT_RISK_RETENTION_THRESHOLD
            {
                at_risk_nodes += 1;
            }
        }
    }

    let mut contradiction_edges = 0_usize;
    let mut contradiction_node_set = HashSet::new();
    for edge in &edges {
        if edge.relation == EdgeRelation::Contradicts {
            contradiction_edges += 1;
            contradiction_node_set.insert(edge.source_id.clone());
            contradiction_node_set.insert(edge.target_id.clone());
        }
    }

    let stale_files = check_stale_files(db, project_root)?;
    let stale_files_count = stale_files.iter().filter(|s| s.status == "stale").count();
    let missing_files_count = stale_files.iter().filter(|s| s.status == "missing").count();

    Ok(BrainHealthReport {
        total_nodes: nodes.len(),
        active_nodes,
        archived_nodes,
        pinned_nodes,
        at_risk_nodes,
        contradiction_edges,
        contradiction_nodes: contradiction_node_set.len(),
        grounded_nodes,
        stale_files_count,
        missing_files_count,
        stale_files,
        tokens_saved,
        recalls_count,
        avg_retention: if nodes.is_empty() {
            0.0
        } else {
            retention_sum / (nodes.len() as f64)
        },
        snapshots_count,
        project_path: project_root.map(|p| p.display().to_string()),
    })
}

pub fn verify_node_file_freshness(
    db: &BrainDatabase,
    node_id: &str,
    project_root: Option<&Path>,
) -> Result<MemoryNodeRecord, DbError> {
    let existing = db
        .with_conn(|conn| load_node_by_id_conn(conn, node_id))?
        .ok_or_else(|| DbError::QueryFailed(format!("node not found: {node_id}")))?;
    let fp = existing
        .file_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DbError::QueryFailed("node has no bound file_path".to_string()))?;

    let resolved = resolve_bound_file_path(fp, project_root);
    let fresh_hash = compute_file_hash(&resolved).ok_or_else(|| {
        DbError::QueryFailed(format!(
            "cannot read bound file on disk: {}",
            resolved.display()
        ))
    })?;
    let now = Utc::now().timestamp_millis();

    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE nodes SET file_hash = ?2, confidence = 1.0, updated_at = ?3 WHERE id = ?1",
            params![node_id, fresh_hash, now],
        )
        .map_err(map_sqlite_error)?;
        load_node_by_id_conn(tx, node_id)?
            .ok_or_else(|| DbError::QueryFailed(format!("node disappeared: {node_id}")))
    })
}

pub fn bulk_update_nodes(
    db: &BrainDatabase,
    node_ids: &[String],
    node_type: Option<NodeType>,
    pinned: Option<bool>,
) -> Result<Vec<MemoryNodeRecord>, DbError> {
    if node_ids.is_empty() || (node_type.is_none() && pinned.is_none()) {
        return Ok(Vec::new());
    }
    let now = Utc::now().timestamp_millis();
    db.with_write_tx(|tx| {
        let mut updated = Vec::new();
        for id in node_ids {
            if let Some(existing) = load_node_by_id_conn(tx, id)? {
                let next_type = node_type.unwrap_or(existing.node_type);
                let next_pinned = pinned.unwrap_or(existing.pinned);
                let next_retention = if next_pinned { 1.0 } else { existing.retention };
                tx.execute(
                    r#"
                    UPDATE nodes
                    SET node_type = ?2, pinned = ?3, retention = ?4, updated_at = ?5
                    WHERE id = ?1
                    "#,
                    params![
                        id,
                        next_type.as_str(),
                        i64::from(next_pinned),
                        next_retention,
                        now,
                    ],
                )
                .map_err(map_sqlite_error)?;
                if let Some(refreshed) = load_node_by_id_conn(tx, id)? {
                    updated.push(refreshed);
                }
            }
        }
        Ok(updated)
    })
}

pub fn bulk_delete_nodes(db: &BrainDatabase, node_ids: &[String]) -> Result<usize, DbError> {
    if node_ids.is_empty() {
        return Ok(0);
    }
    db.with_write_tx(|tx| {
        let mut deleted_total = 0_usize;
        for id in node_ids {
            tx.execute("DELETE FROM vec_nodes WHERE node_id = ?1", params![id])
                .map_err(map_sqlite_error)?;
            tx.execute("DELETE FROM fts_nodes WHERE node_id = ?1", params![id])
                .map_err(map_sqlite_error)?;
            deleted_total += tx
                .execute("DELETE FROM nodes WHERE id = ?1", params![id])
                .map_err(map_sqlite_error)?;
        }
        Ok(deleted_total)
    })
}
