use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::brain::embedder::f32_slice_to_le_bytes;
use crate::db::queries::{
    estimate_tokens, insert_edge_tx, load_all_nodes_conn, EdgeRelation, NodeType,
};
use crate::db::{BrainDatabase, DbError};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsidianImportReport {
    pub imported_nodes: u32,
    pub skipped_nodes: u32,
    pub created_links: u32,
    pub total_files: u32,
    pub duration_ms: u64,
}

#[derive(Debug, Clone)]
struct ParsedMarkdownNote {
    title: String,
    stem_key: String,
    rel_path_key: String,
    aliases: Vec<String>,
    content: String,
    node_type: NodeType,
    pinned: bool,
    wikilinks: Vec<String>,
}

/// One-way import of an Obsidian Vault / `.md` folder into the active `.brain` database.
/// Parses titles, YAML frontmatter, `#tags`, and `[[wikilinks]]`, converting links into
/// `relates_to` neural synapses.
pub fn import_obsidian_vault(
    db: &BrainDatabase,
    vault_dir: &Path,
) -> Result<ObsidianImportReport, DbError> {
    let started = Instant::now();
    if !vault_dir.exists() || !vault_dir.is_dir() {
        return Err(DbError::QueryFailed(format!(
            "Obsidian vault folder does not exist: {}",
            vault_dir.display()
        )));
    }

    let mut md_files = Vec::new();
    collect_markdown_files(vault_dir, &mut md_files)?;
    md_files.sort();

    let total_files = md_files.len() as u32;
    let mut parsed_notes = Vec::with_capacity(md_files.len());
    for file_path in &md_files {
        if let Ok(raw) = std::fs::read_to_string(file_path) {
            if let Some(note) = parse_markdown_note(vault_dir, file_path, &raw) {
                parsed_notes.push(note);
            }
        }
    }

    let existing_nodes = db.with_conn(|conn| load_all_nodes_conn(conn))?;
    let mut lookup: HashMap<String, String> = HashMap::new();
    let mut existing_titles: HashMap<String, String> = HashMap::new();
    for node in &existing_nodes {
        let key = node.title.trim().to_lowercase();
        if !key.is_empty() {
            existing_titles.insert(key.clone(), node.id.clone());
            lookup.insert(key, node.id.clone());
        }
    }

    let now = Utc::now().timestamp_millis();
    let mut imported_nodes = 0_u32;
    let mut skipped_nodes = 0_u32;

    struct PendingInsert {
        id: String,
        note: ParsedMarkdownNote,
        token_estimate: u64,
        embedding_blob: Vec<u8>,
        strength: f64,
    }

    let mut pending_inserts: Vec<PendingInsert> = Vec::new();
    let mut note_node_ids: Vec<(String, Vec<String>)> = Vec::with_capacity(parsed_notes.len());

    for note in parsed_notes {
        let title_key = note.title.trim().to_lowercase();
        if let Some(existing_id) = existing_titles.get(&title_key).cloned() {
            skipped_nodes += 1;
            lookup.entry(note.stem_key.clone()).or_insert_with(|| existing_id.clone());
            lookup
                .entry(note.rel_path_key.clone())
                .or_insert_with(|| existing_id.clone());
            for alias in &note.aliases {
                lookup
                    .entry(alias.to_lowercase())
                    .or_insert_with(|| existing_id.clone());
            }
            note_node_ids.push((existing_id, note.wikilinks));
            continue;
        }

        let id = format!("node-{}", &Uuid::new_v4().to_string()[..8]);
        let token_estimate = estimate_tokens(&format!("{} {}", note.title, note.content));
        let emb = db
            .embedder()
            .embed_text(&format!("{}\n{}", note.title, note.content))?;
        let embedding_blob = f32_slice_to_le_bytes(&emb);
        let strength = if note.node_type == NodeType::Core {
            14.0
        } else {
            6.0
        };

        existing_titles.insert(title_key.clone(), id.clone());
        lookup.insert(title_key, id.clone());
        lookup.entry(note.stem_key.clone()).or_insert_with(|| id.clone());
        lookup
            .entry(note.rel_path_key.clone())
            .or_insert_with(|| id.clone());
        for alias in &note.aliases {
            lookup.entry(alias.to_lowercase()).or_insert_with(|| id.clone());
        }

        let wikilinks = note.wikilinks.clone();
        pending_inserts.push(PendingInsert {
            id: id.clone(),
            note,
            token_estimate,
            embedding_blob,
            strength,
        });
        note_node_ids.push((id, wikilinks));
    }

    let mut created_links = 0_u32;

    db.with_conn(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

        for item in &pending_inserts {
            tx.execute(
                r#"
                INSERT INTO nodes (
                    id, title, content, node_type, pinned, strength, retention,
                    access_count, token_estimate, created_at, last_accessed_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1.0, 1, ?7, ?8, ?8, ?8)
                "#,
                params![
                    item.id,
                    item.note.title,
                    item.note.content,
                    item.note.node_type.as_str(),
                    i64::from(item.note.pinned),
                    item.strength,
                    item.token_estimate as i64,
                    now,
                ],
            )
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            tx.execute(
                "INSERT INTO vec_nodes (node_id, embedding) VALUES (?1, ?2)",
                params![item.id, item.embedding_blob],
            )
            .map_err(|e| DbError::QueryFailed(e.to_string()))?;

            imported_nodes += 1;
        }

        let mut seen_edges: HashSet<(String, String)> = HashSet::new();
        for (source_id, links) in &note_node_ids {
            for target_key in links {
                let Some(target_id) = lookup.get(target_key) else {
                    continue;
                };
                if source_id == target_id {
                    continue;
                }
                if !seen_edges.insert((source_id.clone(), target_id.clone())) {
                    continue;
                }
                if insert_edge_tx(
                    &tx,
                    source_id,
                    target_id,
                    EdgeRelation::RelatesTo,
                    0.75,
                    now,
                )?
                .is_some()
                {
                    created_links += 1;
                }
            }
        }

        tx.commit().map_err(|e| DbError::QueryFailed(e.to_string()))?;
        Ok(())
    })?;

    Ok(ObsidianImportReport {
        imported_nodes,
        skipped_nodes,
        created_links,
        total_files,
        duration_ms: started.elapsed().as_millis().max(1) as u64,
    })
}

fn collect_markdown_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), DbError> {
    let entries = std::fs::read_dir(dir).map_err(|e| DbError::QueryFailed(e.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|e| DbError::QueryFailed(e.to_string()))?;
        let path = entry.path();
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();

        if path.is_dir() {
            if name_str.starts_with('.') || name_str == "node_modules" {
                continue;
            }
            collect_markdown_files(&path, out)?;
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            out.push(path);
        }
    }
    Ok(())
}

fn parse_markdown_note(
    vault_root: &Path,
    file_path: &Path,
    raw_content: &str,
) -> Option<ParsedMarkdownNote> {
    let cleaned = raw_content.trim_start_matches('\u{FEFF}');
    let stem = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled")
        .trim()
        .to_string();
    let rel_path_key = file_path
        .strip_prefix(vault_root)
        .unwrap_or(file_path)
        .with_extension("")
        .to_string_lossy()
        .replace('\\', "/")
        .trim()
        .to_lowercase();

    let (frontmatter, body) = split_frontmatter(cleaned);
    let fm_meta = parse_frontmatter_fields(frontmatter.unwrap_or_default());

    let heading_title = extract_first_h1(body);
    let title = fm_meta
        .title
        .filter(|s| !s.is_empty())
        .or(heading_title)
        .unwrap_or_else(|| stem.clone());

    let inline_tags = extract_inline_tags(body);
    let mut all_tags: Vec<String> = Vec::new();
    let mut tag_seen: HashSet<String> = HashSet::new();
    for tag in fm_meta.tags.into_iter().chain(inline_tags) {
        let norm = tag.trim().trim_start_matches('#').to_lowercase();
        if norm.chars().count() >= 2 && tag_seen.insert(norm.clone()) {
            all_tags.push(norm);
        }
    }

    let wikilinks = extract_wikilinks(body);
    let trimmed_body = body.trim();
    if title.is_empty() && trimmed_body.is_empty() {
        return None;
    }

    let mut final_content = if trimmed_body.is_empty() {
        title.clone()
    } else {
        trimmed_body.to_string()
    };

    // Append frontmatter-only tags so CortexGraph's embedder and FTS5 index them
    let extra_tags: Vec<String> = all_tags
        .iter()
        .map(|t| format!("#{t}"))
        .filter(|hash_tag| !final_content.to_lowercase().contains(hash_tag))
        .collect();
    if !extra_tags.is_empty() {
        final_content.push_str(&format!("\n\n{}", extra_tags.join(" ")));
    }

    let pinned = fm_meta.pinned.unwrap_or(false);
    let lower_rel = rel_path_key.as_str();
    let node_type = fm_meta.node_type.unwrap_or_else(|| {
        if pinned {
            NodeType::Core
        } else if lower_rel.contains("daily")
            || lower_rel.contains("journal")
            || all_tags.iter().any(|t| t == "daily" || t == "episodic" || t == "bugfix")
        {
            NodeType::Episodic
        } else {
            NodeType::Semantic
        }
    });

    Some(ParsedMarkdownNote {
        title,
        stem_key: stem.to_lowercase(),
        rel_path_key,
        aliases: fm_meta.aliases,
        content: final_content,
        node_type,
        pinned,
        wikilinks,
    })
}

#[derive(Default)]
struct FrontmatterFields {
    title: Option<String>,
    tags: Vec<String>,
    aliases: Vec<String>,
    pinned: Option<bool>,
    node_type: Option<NodeType>,
}

fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let normalized = text.trim_start_matches('\r');
    if !normalized.starts_with("---\n") && !normalized.starts_with("---\r\n") {
        return (None, text);
    }
    let after_open = if let Some(rest) = normalized.strip_prefix("---\r\n") {
        rest
    } else if let Some(rest) = normalized.strip_prefix("---\n") {
        rest
    } else {
        return (None, text);
    };

    if let Some(end_idx) = after_open.find("\n---") {
        let fm = &after_open[..end_idx];
        let rest_start = end_idx + 4;
        let rest = after_open[rest_start..]
            .strip_prefix("\r\n")
            .or_else(|| after_open[rest_start..].strip_prefix('\n'))
            .unwrap_or(&after_open[rest_start..]);
        (Some(fm), rest)
    } else {
        (None, text)
    }
}

fn parse_frontmatter_fields(fm: &str) -> FrontmatterFields {
    let mut out = FrontmatterFields::default();
    let mut current_list_key: Option<&str> = None;

    for raw_line in fm.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(item) = line.strip_prefix("- ") {
            let clean = strip_yaml_quotes(item);
            if !clean.is_empty() {
                match current_list_key {
                    Some("tags") => out.tags.push(clean),
                    Some("aliases") => out.aliases.push(clean),
                    _ => {}
                }
            }
            continue;
        }

        current_list_key = None;
        let Some((key_raw, val_raw)) = line.split_once(':') else {
            continue;
        };
        let key = key_raw.trim().to_lowercase();
        let val = val_raw.trim();

        match key.as_str() {
            "title" => {
                let clean = strip_yaml_quotes(val);
                if !clean.is_empty() {
                    out.title = Some(clean);
                }
            }
            "pinned" => {
                let lower = val.to_lowercase();
                if lower == "true" {
                    out.pinned = Some(true);
                } else if lower == "false" {
                    out.pinned = Some(false);
                }
            }
            "type" | "nodetype" | "node_type" => {
                let clean = strip_yaml_quotes(val).to_lowercase();
                if let Ok(parsed) = NodeType::from_db(&clean) {
                    if parsed != NodeType::Archive {
                        out.node_type = Some(parsed);
                    }
                }
            }
            "tags" | "tag" => {
                if val.is_empty() {
                    current_list_key = Some("tags");
                } else {
                    out.tags.extend(parse_yaml_inline_list(val));
                }
            }
            "aliases" | "alias" => {
                if val.is_empty() {
                    current_list_key = Some("aliases");
                } else {
                    out.aliases.extend(parse_yaml_inline_list(val));
                }
            }
            _ => {}
        }
    }
    out
}

fn strip_yaml_quotes(raw: &str) -> String {
    raw.trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim()
        .to_string()
}

fn parse_yaml_inline_list(raw: &str) -> Vec<String> {
    let inner = raw.trim().trim_start_matches('[').trim_end_matches(']');
    inner
        .split([',', ' '])
        .map(strip_yaml_quotes)
        .filter(|s| !s.is_empty())
        .collect()
}

fn extract_first_h1(body: &str) -> Option<String> {
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("# ") {
            let clean = rest.trim();
            if !clean.is_empty() {
                return Some(clean.to_string());
            }
        }
    }
    None
}

fn extract_inline_tags(body: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.starts_with('#') {
            continue;
        }
        for word in trimmed.split_whitespace() {
            if let Some(rest) = word.strip_prefix('#') {
                let clean: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-' || *c == '/')
                    .collect();
                if clean.chars().count() >= 2 && !clean.chars().all(|c| c.is_ascii_digit()) {
                    tags.push(clean.to_lowercase());
                }
            }
        }
    }
    tags
}

pub(crate) fn extract_wikilinks(body: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut seen = HashSet::new();
    let bytes = body.as_bytes();
    let mut i = 0;

    while i + 3 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            // Skip image/asset embeds like `![[diagram.png]]`
            let is_embed = i > 0 && bytes[i - 1] == b'!';
            if let Some(end_rel) = body[i + 2..].find("]]") {
                let raw_inner = &body[i + 2..i + 2 + end_rel];
                if !is_embed && !raw_inner.contains('\n') {
                    let without_alias = raw_inner.split('|').next().unwrap_or(raw_inner);
                    let without_heading = without_alias.split('#').next().unwrap_or(without_alias);
                    let normalized = without_heading
                        .trim()
                        .replace('\\', "/")
                        .trim_end_matches(".md")
                        .to_lowercase();
                    if !normalized.is_empty() && seen.insert(normalized.clone()) {
                        links.push(normalized);
                    }
                    // Also push basename if link used a folder prefix like `folder/note`
                    if let Some((_, tail)) = without_heading.rsplit_once('/') {
                        let tail_norm = tail.trim().trim_end_matches(".md").to_lowercase();
                        if !tail_norm.is_empty() && seen.insert(tail_norm.clone()) {
                            links.push(tail_norm);
                        }
                    }
                }
                i += 2 + end_rel + 2;
                continue;
            }
        }
        i += 1;
    }
    links
}
