use std::collections::{HashMap, HashSet};
use std::time::Instant;

use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::brain::embedder::{cosine_similarity, f32_slice_to_le_bytes};
use crate::brain::plasticity::{decay_synapse_weight, ARCHIVE_RETENTION_THRESHOLD};
use crate::db::queries::{
    estimate_tokens, load_all_edges_conn, load_all_nodes_conn, EdgeRelation, MemoryEdgeRecord,
    NodeType,
};
use crate::db::snapshots::{create_auto_sleep_snapshot_in_dir, default_snapshots_dir_for_brain};
use crate::db::{map_sqlite_error, BrainDatabase, DbError};

const DUPLICATE_COSINE_THRESHOLD: f32 = 0.90;
const EDGE_DECAY_FACTOR: f64 = 0.94;
const MIN_EDGE_WEIGHT: f64 = 0.12;
/// Minimum idle time before a synapse begins decaying during Sleep Phase (24 hours).
pub const EDGE_DECAY_COOLDOWN_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SleepConsolidationReport {
    pub merged_duplicates: u32,
    pub archived_nodes: u32,
    pub decayed_edges: u32,
    pub pruned_edges: u32,
    pub relinked_edges: u32,
    pub tokens_saved_estimate: u64,
    pub duration_ms: u64,
    #[serde(default)]
    pub snapshot_id: Option<String>,
    #[serde(default)]
    pub snapshot_path: Option<String>,
}

/// Runs background memory consolidation ("Sleep Phase"):
/// 1. Deduplicates high-similarity non-core/non-pinned nodes, merging tags/context and
///    transferring/averaging incoming & outgoing synapses onto the survivor.
/// 2. Archives unpinned nodes whose retention fell below `ARCHIVE_RETENTION_THRESHOLD`.
/// 3. Decays and prunes stale synapse weights.
/// 4. Reports tokens saved for future `memory_recall` calls.
pub fn run_consolidation(db: &BrainDatabase) -> Result<SleepConsolidationReport, DbError> {
    let started = Instant::now();
    let now = Utc::now().timestamp_millis();

    let mut snapshot_id: Option<String> = None;
    let mut snapshot_path: Option<String> = None;
    if let Some(snap_dir) = default_snapshots_dir_for_brain(db.path()) {
        if db.path().exists() {
            let info = create_auto_sleep_snapshot_in_dir(db, &snap_dir)?;
            snapshot_id = Some(info.id);
            snapshot_path = Some(info.path);
        }
    }

    let (all_nodes, all_edges_initial) = db.with_conn(|conn| {
        let nodes = load_all_nodes_conn(conn)?;
        let edges = load_all_edges_conn(conn)?;
        Ok((nodes, edges))
    })?;

    // Never merge nodes that participate in a `contradicts` relation
    let mut contradiction_pairs: HashSet<(String, String)> = HashSet::new();
    for edge in &all_edges_initial {
        if edge.relation == EdgeRelation::Contradicts {
            contradiction_pairs.insert((edge.source_id.clone(), edge.target_id.clone()));
            contradiction_pairs.insert((edge.target_id.clone(), edge.source_id.clone()));
        }
    }

    let mut embeddings: Vec<(String, Vec<f32>)> = Vec::with_capacity(all_nodes.len());
    for node in &all_nodes {
        let vec = db
            .embedder()
            .embed_text(&format!("{}\n{}", node.title, node.content))?;
        embeddings.push((node.id.clone(), vec));
    }

    let mut merged_duplicates = 0_u32;
    let mut archived_nodes = 0_u32;
    let mut decayed_edges = 0_u32;
    let mut pruned_edges = 0_u32;
    let mut relinked_edges = 0_u32;
    let mut tokens_saved_estimate = 0_u64;

    let mut removed_ids: HashSet<String> = HashSet::new();
    let mut merge_pairs: Vec<(String, String)> = Vec::new();

    for i in 0..all_nodes.len() {
        let a = &all_nodes[i];
        if a.pinned
            || a.node_type == NodeType::Core
            || a.node_type == NodeType::Archive
            || removed_ids.contains(&a.id)
        {
            continue;
        }
        for j in (i + 1)..all_nodes.len() {
            let b = &all_nodes[j];
            if b.pinned
                || b.node_type == NodeType::Core
                || b.node_type == NodeType::Archive
                || removed_ids.contains(&b.id)
                || contradiction_pairs.contains(&(a.id.clone(), b.id.clone()))
            {
                continue;
            }
            let sim = cosine_similarity(&embeddings[i].1, &embeddings[j].1);
            let same_title = a.title.trim().eq_ignore_ascii_case(b.title.trim());
            if sim >= DUPLICATE_COSINE_THRESHOLD || same_title {
                let (survivor, dup) = if a.strength >= b.strength {
                    (a.id.clone(), b.id.clone())
                } else {
                    (b.id.clone(), a.id.clone())
                };
                removed_ids.insert(dup.clone());
                merge_pairs.push((survivor, dup));
            }
        }
    }

    // Track cumulative content/token updates per survivor (even if multiple duplicates merge into one)
    let mut survivor_contents: HashMap<String, (String, String)> = HashMap::new();
    for node in &all_nodes {
        survivor_contents.insert(node.id.clone(), (node.title.clone(), node.content.clone()));
    }

    let mut duplicate_map: HashMap<String, String> = HashMap::new();
    for (survivor_id, dup_id) in &merge_pairs {
        // Resolve transitive survivor chain just in case
        let mut root_survivor = survivor_id.clone();
        while let Some(next) = duplicate_map.get(&root_survivor) {
            root_survivor = next.clone();
        }
        duplicate_map.insert(dup_id.clone(), root_survivor.clone());

        if let (Some((s_title, s_content)), Some((_, d_content))) = (
            survivor_contents.get(&root_survivor).cloned(),
            survivor_contents.get(dup_id).cloned(),
        ) {
            let merged_content = merge_context_and_tags(&s_content, &d_content);
            survivor_contents.insert(root_survivor, (s_title, merged_content));
        }
        if let Some(dup_node) = all_nodes.iter().find(|n| &n.id == dup_id) {
            tokens_saved_estimate += dup_node.token_estimate;
        }
    }

    let mut survivor_updates: Vec<(String, String, u64, Vec<u8>)> = Vec::new();
    let updated_survivors: HashSet<String> = duplicate_map.values().cloned().collect();
    for survivor_id in updated_survivors {
        if let Some((title, merged_content)) = survivor_contents.get(&survivor_id) {
            let tokens = estimate_tokens(&format!("{title} {merged_content}"));
            let emb = db
                .embedder()
                .embed_text(&format!("{title}\n{merged_content}"))?;
            survivor_updates.push((
                survivor_id,
                merged_content.clone(),
                tokens,
                f32_slice_to_le_bytes(&emb),
            ));
        }
    }

    db.with_write_tx(|tx| {
        // 1. Update merged survivor content & embeddings
        for (survivor_id, merged_content, tokens, vec_blob) in &survivor_updates {
            tx.execute(
                "UPDATE nodes SET content = ?2, token_estimate = ?3, strength = MIN(30.0, strength + 1.5), updated_at = ?4 WHERE id = ?1",
                params![survivor_id, merged_content, *tokens as i64, now],
            )
            .map_err(map_sqlite_error)?;

            tx.execute(
                "DELETE FROM vec_nodes WHERE node_id = ?1",
                params![survivor_id],
            )
            .map_err(map_sqlite_error)?;
            tx.execute(
                "INSERT INTO vec_nodes (node_id, embedding) VALUES (?1, ?2)",
                params![survivor_id, vec_blob],
            )
            .map_err(map_sqlite_error)?;
        }

        // 2. Transfer and combine incoming/outgoing synapses onto survivors (averaging/boosting weights)
        if !duplicate_map.is_empty() {
            let all_edges = load_all_edges_conn(tx)?;
            let mut combined: HashMap<(String, String, &'static str), MemoryEdgeRecord> =
                HashMap::new();

            for edge in all_edges {
                let touches_dup = duplicate_map.contains_key(&edge.source_id)
                    || duplicate_map.contains_key(&edge.target_id);
                let mapped_src = duplicate_map
                    .get(&edge.source_id)
                    .cloned()
                    .unwrap_or_else(|| edge.source_id.clone());
                let mapped_dst = duplicate_map
                    .get(&edge.target_id)
                    .cloned()
                    .unwrap_or_else(|| edge.target_id.clone());

                if mapped_src == mapped_dst {
                    continue;
                }
                if touches_dup {
                    relinked_edges += 1;
                }

                let fwd_key = (mapped_src.clone(), mapped_dst.clone(), edge.relation.as_str());
                let rev_key = (mapped_dst.clone(), mapped_src.clone(), edge.relation.as_str());
                let key = if combined.contains_key(&rev_key) {
                    rev_key
                } else {
                    fwd_key
                };
                combined
                    .entry(key)
                    .and_modify(|existing| {
                        // Combine overlapping synapse weights smoothly instead of dropping one
                        let avg_w = (existing.weight + edge.weight) * 0.5;
                        existing.weight = (avg_w + 0.08).clamp(0.05, 1.0);
                        existing.fire_count += edge.fire_count;
                        existing.last_fired_at = existing.last_fired_at.max(edge.last_fired_at);
                    })
                    .or_insert(MemoryEdgeRecord {
                        source_id: mapped_src,
                        target_id: mapped_dst,
                        relation: edge.relation,
                        weight: edge.weight,
                        fire_count: edge.fire_count,
                        last_fired_at: edge.last_fired_at,
                    });
            }

            tx.execute("DELETE FROM edges", [])
                .map_err(map_sqlite_error)?;

            for edge in combined.into_values() {
                tx.execute(
                    r#"
                    INSERT INTO edges (source_id, target_id, relation, weight, fire_count, last_fired_at)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                    "#,
                    params![
                        edge.source_id,
                        edge.target_id,
                        edge.relation.as_str(),
                        (edge.weight * 1000.0).round() / 1000.0,
                        edge.fire_count as i64,
                        edge.last_fired_at
                    ],
                )
                .map_err(map_sqlite_error)?;
            }

            // Preserve revision provenance before deleting duplicate node rows (ON DELETE CASCADE)
            for (dup_id, survivor_id) in &duplicate_map {
                tx.execute(
                    "UPDATE node_revisions SET node_id = ?2 WHERE node_id = ?1 AND superseded_by_id != ?2",
                    params![dup_id, survivor_id],
                )
                .map_err(map_sqlite_error)?;
                tx.execute(
                    "UPDATE node_revisions SET superseded_by_id = ?2 WHERE superseded_by_id = ?1 AND node_id != ?2",
                    params![dup_id, survivor_id],
                )
                .map_err(map_sqlite_error)?;
                tx.execute("DELETE FROM vec_nodes WHERE node_id = ?1", params![dup_id])
                    .map_err(map_sqlite_error)?;
                tx.execute("DELETE FROM nodes WHERE id = ?1", params![dup_id])
                    .map_err(map_sqlite_error)?;
                merged_duplicates += 1;
            }
        }

        // 3. Archive weak unpinned nodes
        let current_nodes = load_all_nodes_conn(tx)?;
        for node in current_nodes {
            if !node.pinned
                && node.node_type != NodeType::Core
                && node.node_type != NodeType::Archive
                && node.retention < ARCHIVE_RETENTION_THRESHOLD
            {
                tx.execute(
                    "UPDATE nodes SET node_type = 'archive', updated_at = ?2 WHERE id = ?1",
                    params![node.id, now],
                )
                .map_err(map_sqlite_error)?;
                archived_nodes += 1;
                tokens_saved_estimate += node.token_estimate;
            }
        }

        // 4. Decay & prune stale edges (skipping contradictions and recently fired synapses)
        let current_edges = load_all_edges_conn(tx)?;
        for edge in current_edges {
            if edge.relation == EdgeRelation::Contradicts {
                // Keep contradiction provenance intact, only gentle decay
                continue;
            }
            if now.saturating_sub(edge.last_fired_at) < EDGE_DECAY_COOLDOWN_MS {
                continue;
            }
            let next_weight =
                (decay_synapse_weight(edge.weight, EDGE_DECAY_FACTOR) * 1000.0).round() / 1000.0;
            if next_weight < MIN_EDGE_WEIGHT {
                tx.execute(
                    "DELETE FROM edges WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3",
                    params![edge.source_id, edge.target_id, edge.relation.as_str()],
                )
                .map_err(map_sqlite_error)?;
                pruned_edges += 1;
                decayed_edges += 1;
            } else if next_weight < edge.weight {
                tx.execute(
                    "UPDATE edges SET weight = ?4 WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3",
                    params![
                        edge.source_id,
                        edge.target_id,
                        edge.relation.as_str(),
                        next_weight
                    ],
                )
                .map_err(map_sqlite_error)?;
                decayed_edges += 1;
            }
        }

        Ok(())
    })?;

    Ok(SleepConsolidationReport {
        merged_duplicates,
        archived_nodes,
        decayed_edges,
        pruned_edges,
        relinked_edges,
        tokens_saved_estimate,
        duration_ms: started.elapsed().as_millis().max(1) as u64,
        snapshot_id,
        snapshot_path,
    })
}

fn merge_context_and_tags(survivor_content: &str, dup_content: &str) -> String {
    let s_trim = survivor_content.trim();
    let d_trim = dup_content.trim();
    if d_trim.is_empty() || s_trim.contains(d_trim) {
        return s_trim.to_string();
    }
    if s_trim.is_empty() {
        return d_trim.to_string();
    }

    let mut existing_lines: HashSet<String> = s_trim
        .lines()
        .map(|l| l.trim().to_lowercase())
        .filter(|l| !l.is_empty())
        .collect();

    let mut extra_lines: Vec<String> = Vec::new();
    for line in d_trim.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = trimmed.to_lowercase();
        if existing_lines.insert(norm) {
            extra_lines.push(trimmed.to_string());
        }
    }

    if extra_lines.is_empty() {
        s_trim.to_string()
    } else {
        format!("{}\n{}", s_trim, extra_lines.join("\n"))
    }
}
