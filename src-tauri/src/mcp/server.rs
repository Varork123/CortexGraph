use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::brain::scanner::scan_project_structure;
use crate::brain::sleep;
use crate::db::cartridges::{
    build_registry_summary, cartridges_folder_path, get_project_binding, load_registry,
    paths_equal_path, record_recent_path, sanitize_cartridge_slug, save_registry,
    set_project_binding,
};
use crate::db::queries::{
    check_stale_files, commit_node, delete_edges_between, delete_node_checked,
    hybrid_recall_with_options, load_graph_snapshot, load_node_by_id, load_node_revisions,
    load_recent_revisions, reinforce_nodes, update_node_with_revision, CommitNodeInput,
    ContradictionFlag, EdgeRelation, LinkedNodeSummary, NodeType, RecallResult, UpdateNodeInput,
};
use crate::db::templates::{apply_cartridge_template, CartridgeTemplateId};
use crate::db::BrainDatabase;

#[derive(Clone)]
pub struct McpServerContext {
    pub db: Arc<RwLock<BrainDatabase>>,
    pub app_data_dir: PathBuf,
    pub default_brain_path: PathBuf,
}

impl McpServerContext {
    pub fn current_db(&self) -> Result<BrainDatabase, (i64, String)> {
        self.db
            .read()
            .map(|guard| guard.clone())
            .map_err(|_| (-32000, "database lock poisoned".to_string()))
    }
}

#[derive(Debug, Error)]
pub enum McpError {
    #[error("invalid JSON-RPC payload: {0}")]
    InvalidPayload(String),
    #[error("unknown MCP tool: {0}")]
    UnknownTool(String),
    #[error("database error: {0}")]
    Database(#[from] crate::db::DbError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceHitSummary {
    pub id: String,
    pub title: String,
    pub node_type: NodeType,
    pub hop: u8,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SynapsePulseEvent {
    pub query: String,
    pub matched_node_ids: Vec<String>,
    pub activated_edge_keys: Vec<String>,
    pub estimated_tokens_saved: u64,
    #[serde(default)]
    pub hits: Vec<TraceHitSummary>,
    #[serde(default)]
    pub source: String,
}

pub trait PulseEmitter: Send + Sync {
    fn emit_synapse_pulse(&self, payload: &SynapsePulseEvent);
    fn emit_node_committed(
        &self,
        node: &crate::db::queries::MemoryNodeRecord,
        linked_nodes: &[LinkedNodeSummary],
        potential_contradictions: &[String],
        contradiction_flags: &[ContradictionFlag],
        source: &str,
    );
}

#[derive(Debug, Default)]
pub struct NoopPulseEmitter;

impl PulseEmitter for NoopPulseEmitter {
    fn emit_synapse_pulse(&self, _payload: &SynapsePulseEvent) {}
    fn emit_node_committed(
        &self,
        _node: &crate::db::queries::MemoryNodeRecord,
        _linked_nodes: &[LinkedNodeSummary],
        _potential_contradictions: &[String],
        _contradiction_flags: &[ContradictionFlag],
        _source: &str,
    ) {
    }
}

#[derive(Debug, Clone, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

/// Processes a single MCP JSON-RPC 2.0 request against a standalone `BrainDatabase`.
pub fn handle_jsonrpc_value(
    db: &BrainDatabase,
    emitter: &dyn PulseEmitter,
    raw: Value,
) -> Option<Value> {
    let base_dir = db
        .path()
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("cortexgraph-mcp"));
    let default_brain_path = if db.path().as_os_str().is_empty() || db.path().to_str() == Some(":memory:") {
        base_dir.join("default.brain")
    } else {
        db.path().to_path_buf()
    };
    let ctx = McpServerContext {
        db: Arc::new(RwLock::new(db.clone())),
        app_data_dir: base_dir,
        default_brain_path,
    };
    handle_jsonrpc_with_context(&ctx, emitter, raw)
}

/// Processes a single MCP JSON-RPC 2.0 request with cartridge-aware server context
/// (`None` for notifications).
pub fn handle_jsonrpc_with_context(
    ctx: &McpServerContext,
    emitter: &dyn PulseEmitter,
    raw: Value,
) -> Option<Value> {
    let req: JsonRpcRequest = match serde_json::from_value(raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            return Some(jsonrpc_error(Value::Null, -32600, &format!("Invalid Request: {err}")));
        }
    };

    let Some(id) = req.id.clone() else {
        // Notification (e.g. `notifications/initialized`) requires no response
        return None;
    };

    let response = match req.method.as_str() {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {
                "tools": {}
            },
            "serverInfo": {
                "name": "cortexgraph",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({
            "tools": [
                {
                    "name": "memory_recall",
                    "description": "Search CortexGraph long-term neural memory BEFORE starting a task, making architectural decisions, editing project config, or debugging recurring issues. Uses hybrid RRF (vector embeddings + FTS5 BM25 + 1-2 hop weighted synapse traversal) to return compact, token-efficient project facts, conventions, past bug fixes, and architecture context.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "query": {
                                "type": "string",
                                "description": "Concise search query describing the current task, module, error, config, or architectural topic."
                            },
                            "limit": {
                                "type": "integer",
                                "minimum": 1,
                                "maximum": 20,
                                "default": 4,
                                "description": "Maximum number of memory neurons to return (default 4)."
                            },
                            "minRetention": {
                                "type": "number",
                                "minimum": 0.0,
                                "maximum": 1.0,
                                "default": 0.1,
                                "description": "Minimum Ebbinghaus retention threshold (0.0-1.0). Lower to include older or archived memories."
                            },
                            "focus": {
                                "type": "string",
                                "description": "Optional working focus or comma-separated task tags (e.g. 'auth,db' or 'billing') to boost matching neurons."
                            }
                        },
                        "required": ["query"]
                    }
                },
                {
                    "name": "memory_commit",
                    "description": "Persist important durable knowledge into CortexGraph when you establish or discover project architecture ('core'), technical rules/configs/conventions ('semantic'), or resolved bugs/root causes/session findings ('episodic'). Automatically embeds the note, finds semantically close neurons, creates typed weighted synapses (relates_to, part_of, depends_on, fixes, contradicts), preserves revision history on conflicts, and returns the created links.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "title": {
                                "type": "string",
                                "description": "Short, clear title summarizing the decision, rule, config, or bug fix."
                            },
                            "content": {
                                "type": "string",
                                "description": "Concise, self-contained Markdown explanation including concrete paths, ports, commands, root causes, or constraints."
                            },
                            "nodeType": {
                                "type": "string",
                                "enum": ["core", "semantic", "episodic"],
                                "default": "semantic",
                                "description": "'core' for foundational architecture/invariants, 'semantic' for technical facts/settings/patterns, 'episodic' for specific bug fixes/events."
                            },
                            "pinned": {
                                "type": "boolean",
                                "default": false,
                                "description": "Pin critical project rules or configurations so they never decay along the forgetting curve."
                            },
                            "linkToId": {
                                "type": "string",
                                "description": "Optional existing node ID to explicitly link this new neuron to (in addition to automatic semantic linking)."
                            },
                            "relation": {
                                "type": "string",
                                "enum": ["relates_to", "part_of", "depends_on", "fixes", "derived_from", "contradicts"],
                                "description": "Optional preferred edge relation type when linking."
                            },
                            "filePath": {
                                "type": "string",
                                "description": "Optional project file path grounded to this neuron (used for staleness detection when the file changes)."
                            },
                            "tags": {
                                "type": "string",
                                "description": "Optional comma-separated task/domain tags (e.g. 'auth,api,security')."
                            },
                            "confidence": {
                                "type": "number",
                                "minimum": 0.05,
                                "maximum": 1.0,
                                "description": "Optional confidence score (0.05-1.0, default 1.0)."
                            }
                        },
                        "required": ["title", "content"]
                    }
                },
                {
                    "name": "memory_reinforce",
                    "description": "Reinforce recalled memory neurons after they proved useful or accurate during the current task. Boosts Ebbinghaus retention back to 100%, increases memory stability S, restores archived nodes if recalled, and strengthens connected Hebbian synapses.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "nodeIds": {
                                "type": "array",
                                "items": { "type": "string" },
                                "description": "IDs of memory neurons that were helpful in solving the task."
                            },
                            "boost": {
                                "type": "number",
                                "default": 2.5,
                                "description": "Stability boost amount (default 2.5)."
                            }
                        },
                        "required": ["nodeIds"]
                    }
                },
                {
                    "name": "memory_sleep",
                    "description": "Run CortexGraph Sleep Phase consolidation: deduplicates near-identical memories while transferring/merging their synapses, archives unpinned memories below retention threshold, and decays/prunes stale edges.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {}
                    }
                },
                {
                    "name": "memory_revisions",
                    "description": "Read immutable contradiction and supersession revision history from `node_revisions`. Provide `nodeId` to inspect revisions for a specific neuron (plus its current state), or omit `nodeId` to list recent revisions across the active cartridge.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "nodeId": {
                                "type": "string",
                                "description": "Optional memory neuron ID to inspect revisions for."
                            },
                            "limit": {
                                "type": "integer",
                                "minimum": 1,
                                "maximum": 50,
                                "default": 10,
                                "description": "Maximum number of recent revisions to return when `nodeId` is omitted."
                            }
                        }
                    }
                },
                {
                    "name": "memory_status",
                    "description": "Inspect active brain cartridge status, counts by node type, total edges, tokens saved, and optionally fetch full details and edges for a specific `nodeId`.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "nodeId": {
                                "type": "string",
                                "description": "Optional neuron ID to inspect in full detail along with its connected edges."
                            },
                            "limit": {
                                "type": "integer",
                                "minimum": 1,
                                "maximum": 50,
                                "default": 10,
                                "description": "Maximum number of compact node summaries to include (default 10)."
                            }
                        }
                    }
                },
                {
                    "name": "memory_update",
                    "description": "Update an existing memory neuron's title, content, layer (`nodeType`), or `pinned` status while preserving its previous title and content in immutable `node_revisions` history.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "nodeId": {
                                "type": "string",
                                "description": "ID of the existing memory neuron to update."
                            },
                            "title": {
                                "type": "string",
                                "description": "Optional replacement title."
                            },
                            "content": {
                                "type": "string",
                                "description": "Optional replacement Markdown content."
                            },
                            "nodeType": {
                                "type": "string",
                                "enum": ["core", "semantic", "episodic", "archive"],
                                "description": "Optional replacement cognitive layer."
                            },
                            "pinned": {
                                "type": "boolean",
                                "description": "Optional pinned flag (pinned neurons are immune to Ebbinghaus forgetting)."
                            },
                            "reason": {
                                "type": "string",
                                "description": "Optional explanation stored in `node_revisions`."
                            },
                            "filePath": {
                                "type": "string",
                                "description": "Optional replacement bound project file path."
                            },
                            "tags": {
                                "type": "string",
                                "description": "Optional comma-separated task/domain tags."
                            }
                        },
                        "required": ["nodeId"]
                    }
                },
                {
                    "name": "memory_delete",
                    "description": "Delete a memory neuron by `nodeId` (cascading its synapses and vectors), or delete synapse edge(s) between `sourceId` and `targetId` (optionally filtered by `relation`).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "nodeId": {
                                "type": "string",
                                "description": "ID of the neuron to delete."
                            },
                            "sourceId": {
                                "type": "string",
                                "description": "Source neuron ID when deleting synapse edge(s)."
                            },
                            "targetId": {
                                "type": "string",
                                "description": "Target neuron ID when deleting synapse edge(s)."
                            },
                            "relation": {
                                "type": "string",
                                "enum": ["relates_to", "part_of", "depends_on", "fixes", "derived_from", "contradicts"],
                                "description": "Optional edge relation filter when deleting between `sourceId` and `targetId`."
                            }
                        }
                    }
                },
                {
                    "name": "memory_cartridge",
                    "description": "List `.brain` cartridges and inspect the active brain profile, switch to an existing cartridge by `path` or `name`, or create and activate a new `.brain` cartridge.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "action": {
                                "type": "string",
                                "enum": ["list", "switch", "create"],
                                "default": "list",
                                "description": "'list' to view profiles, 'switch' to activate another cartridge, 'create' to create and switch to a new cartridge."
                            },
                            "name": {
                                "type": "string",
                                "description": "Cartridge name/slug for 'create' or 'switch'."
                            },
                            "path": {
                                "type": "string",
                                "description": "Full `.brain` file path for 'switch'."
                            },
                            "seedStarter": {
                                "type": "boolean",
                                "default": false,
                                "description": "Whether to seed starter nodes when creating a new cartridge (default false)."
                            },
                            "template": {
                                "type": "string",
                                "enum": ["blank", "demo", "roblox_gamedev", "web_saas", "ai_automation", "personal_knowledge"],
                                "description": "Optional domain starter template when creating a new cartridge."
                            },
                            "projectPath": {
                                "type": "string",
                                "description": "Optional project folder path to bind to the created or switched cartridge."
                            }
                        }
                    }
                },
                {
                    "name": "memory_project_scan",
                    "description": "Scan a project directory tree (skipping node_modules, target, .git, dist, etc.), analyze manifests/configs (Cargo.toml, package.json, pyproject.toml, .luau/Rojo), languages, entry points, and architectural zones, and upsert a structured Project Passport ('core') + zone neurons ('semantic') grounded to real files.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "projectPath": {
                                "type": "string",
                                "description": "Optional path to project root. Defaults to the cartridge's bound projectPath or current working directory."
                            },
                            "commitToBrain": {
                                "type": "boolean",
                                "default": true,
                                "description": "Whether to persist the scanned passport and zone neurons into the active .brain (default true)."
                            }
                        }
                    }
                },
                {
                    "name": "memory_project_overview",
                    "description": "Get a compact, token-efficient '30-second project passport': core rules & architecture, active contradictions, stale grounded files warning, and key recent insights. Ideal at the start of an agent session before editing files.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "focus": {
                                "type": "string",
                                "description": "Optional working focus or task keywords/tags to prioritize relevant rules."
                            },
                            "maxTokens": {
                                "type": "integer",
                                "minimum": 150,
                                "maximum": 3000,
                                "default": 900,
                                "description": "Approximate token budget for the compact overview (default 900)."
                            }
                        }
                    }
                }
            ]
        })),
        "tools/call" => handle_tools_call(ctx, emitter, &req.params),
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    Some(match response {
        Ok(result) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        }),
        Err((code, msg)) => jsonrpc_error(id, code, &msg),
    })
}

fn handle_tools_call(
    ctx: &McpServerContext,
    emitter: &dyn PulseEmitter,
    params: &Value,
) -> Result<Value, (i64, String)> {
    let db = ctx.current_db()?;
    let db = &db;
    let tool_name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((-32602, "missing tool name".to_string()))?;
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

    match tool_name {
        "memory_recall" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .ok_or((-32602, "missing 'query' argument".to_string()))?;
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(4) as usize;
            let min_retention = args
                .get("minRetention")
                .and_then(Value::as_f64)
                .unwrap_or(0.1);
            let focus_raw = args.get("focus").and_then(Value::as_str).unwrap_or("");
            let focus_tags: Vec<String> = focus_raw
                .split(|c: char| c == ',' || c.is_whitespace())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();

            let reg = load_registry(&ctx.app_data_dir, &ctx.default_brain_path);
            let project_root = get_project_binding(&reg, db.path())
                .map(PathBuf::from)
                .or_else(|| std::env::current_dir().ok());

            let recall: RecallResult = hybrid_recall_with_options(
                db,
                query,
                limit,
                min_retention,
                if focus_tags.is_empty() {
                    None
                } else {
                    Some(&focus_tags)
                },
                project_root.as_deref(),
            )
            .map_err(|e| (-32000, e.to_string()))?;

            let trace_hits: Vec<TraceHitSummary> = recall
                .hits
                .iter()
                .map(|h| TraceHitSummary {
                    id: h.node.id.clone(),
                    title: h.node.title.clone(),
                    node_type: h.node.node_type,
                    hop: h.hop,
                    score: h.score,
                })
                .collect();

            emitter.emit_synapse_pulse(&SynapsePulseEvent {
                query: recall.query.clone(),
                matched_node_ids: recall.matched_node_ids.clone(),
                activated_edge_keys: recall.activated_edge_keys.clone(),
                estimated_tokens_saved: recall.estimated_tokens_saved,
                hits: trace_hits,
                source: "mcp".to_string(),
            });

            let compact_items: Vec<Value> = recall
                .hits
                .iter()
                .map(|h| {
                    let mut item = json!({
                        "id": h.node.id,
                        "title": h.node.title,
                        "type": h.node.node_type.as_str(),
                        "retention": h.node.retention,
                        "hop": h.hop,
                        "score": h.score,
                        "content": h.node.content,
                    });
                    if let Some(fp) = &h.node.file_path {
                        item["filePath"] = json!(fp);
                    }
                    if !h.node.tags.is_empty() {
                        item["tags"] = json!(h.node.tags);
                    }
                    if let Some(stale) = &h.stale_status {
                        item["potentiallyStale"] = json!(true);
                        item["staleStatus"] = json!(stale);
                    }
                    item
                })
                .collect();

            let text = serde_json::to_string_pretty(&json!({
                "matches": compact_items,
                "estimatedTokensSaved": recall.estimated_tokens_saved
            }))
            .unwrap_or_default();

            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        "memory_commit" => {
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .ok_or((-32602, "missing 'title' argument".to_string()))?
                .to_string();
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .ok_or((-32602, "missing 'content' argument".to_string()))?
                .to_string();
            let node_type = match args.get("nodeType").and_then(Value::as_str) {
                Some("core") => NodeType::Core,
                Some("episodic") => NodeType::Episodic,
                _ => NodeType::Semantic,
            };
            let pinned = args.get("pinned").and_then(Value::as_bool);
            let link_to_id = args
                .get("linkToId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let relation = args
                .get("relation")
                .and_then(Value::as_str)
                .and_then(|s| EdgeRelation::from_db(s).ok());
            let file_path = args
                .get("filePath")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let tags = args
                .get("tags")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let confidence = args.get("confidence").and_then(Value::as_f64);

            let reg = load_registry(&ctx.app_data_dir, &ctx.default_brain_path);
            let file_hash = file_path.as_deref().and_then(|fp| {
                let p = PathBuf::from(fp);
                if p.is_absolute() {
                    crate::db::queries::compute_file_hash(&p)
                } else {
                    get_project_binding(&reg, db.path())
                        .map(PathBuf::from)
                        .or_else(|| std::env::current_dir().ok())
                        .and_then(|root| crate::db::queries::compute_file_hash(&root.join(p)))
                }
            });

            let result = commit_node(
                db,
                CommitNodeInput {
                    title,
                    content,
                    node_type,
                    pinned,
                    link_to_id,
                    relation,
                    file_path,
                    file_hash,
                    source_kind: Some("mcp".to_string()),
                    confidence,
                    tags,
                },
            )
            .map_err(|e| (-32000, e.to_string()))?;

            emitter.emit_node_committed(
                &result.node,
                &result.linked_nodes,
                &result.potential_contradictions,
                &result.contradiction_flags,
                "mcp",
            );
            if !result.created_edges.is_empty() {
                let edge_keys: Vec<String> = result
                    .created_edges
                    .iter()
                    .map(|e| format!("{}->{}", e.source_id, e.target_id))
                    .collect();
                emitter.emit_synapse_pulse(&SynapsePulseEvent {
                    query: result.node.title.clone(),
                    matched_node_ids: vec![result.node.id.clone()],
                    activated_edge_keys: edge_keys,
                    estimated_tokens_saved: 0,
                    hits: Vec::new(),
                    source: "mcp".to_string(),
                });
            }

            let link_summary = if result.linked_nodes.is_empty() {
                format!("Saved '{}' ({}) with no automatic links.", result.node.title, result.node.id)
            } else {
                let peers: Vec<String> = result
                    .linked_nodes
                    .iter()
                    .map(|l| format!("{} [{} {:.2}]", l.title, l.relation.as_str(), l.weight))
                    .collect();
                format!(
                    "Saved '{}' ({}) and linked to {} node(s): {}",
                    result.node.title,
                    result.node.id,
                    result.linked_nodes.len(),
                    peers.join(", ")
                )
            };

            let text = serde_json::to_string_pretty(&json!({
                "summary": link_summary,
                "node": result.node,
                "createdEdges": result.created_edges,
                "linkedNodes": result.linked_nodes,
                "potentialContradictions": result.potential_contradictions,
                "contradictionFlags": result.contradiction_flags,
                "hasContradiction": !result.contradiction_flags.is_empty()
            }))
            .unwrap_or_default();
            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        "memory_reinforce" => {
            let node_ids: Vec<String> = args
                .get("nodeIds")
                .and_then(Value::as_array)
                .ok_or((-32602, "missing 'nodeIds' array".to_string()))?
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect();
            let boost = args.get("boost").and_then(Value::as_f64).unwrap_or(2.5);

            let updated = reinforce_nodes(db, &node_ids, boost).map_err(|e| (-32000, e.to_string()))?;

            emitter.emit_synapse_pulse(&SynapsePulseEvent {
                query: "reinforce".to_string(),
                matched_node_ids: updated.iter().map(|n| n.id.clone()).collect(),
                activated_edge_keys: Vec::new(),
                estimated_tokens_saved: 0,
                hits: Vec::new(),
                source: "mcp".to_string(),
            });

            let text = serde_json::to_string_pretty(&json!({
                "reinforcedCount": updated.len(),
                "nodes": updated.iter().map(|n| json!({
                    "id": n.id,
                    "strength": n.strength,
                    "retention": n.retention
                })).collect::<Vec<_>>()
            }))
            .unwrap_or_default();

            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        "memory_sleep" => {
            let report = sleep::run_consolidation(db).map_err(|e| (-32000, e.to_string()))?;

            emitter.emit_synapse_pulse(&SynapsePulseEvent {
                query: "sleep_consolidation".to_string(),
                matched_node_ids: Vec::new(),
                activated_edge_keys: Vec::new(),
                estimated_tokens_saved: report.tokens_saved_estimate,
                hits: Vec::new(),
                source: "mcp".to_string(),
            });

            let text = serde_json::to_string_pretty(&json!({
                "summary": format!(
                    "Sleep consolidation completed in {} ms: merged {} duplicate(s), archived {} node(s), relinked {} edge(s), pruned {} edge(s), ~{} tokens saved.",
                    report.duration_ms,
                    report.merged_duplicates,
                    report.archived_nodes,
                    report.relinked_edges,
                    report.pruned_edges,
                    report.tokens_saved_estimate
                ),
                "report": report
            }))
            .unwrap_or_default();

            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        "memory_revisions" => {
            let node_id = args
                .get("nodeId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;

            let payload = if let Some(id) = node_id {
                let revisions = load_node_revisions(db, id).map_err(|e| (-32000, e.to_string()))?;
                let node = load_node_by_id(db, id).map_err(|e| (-32000, e.to_string()))?;
                json!({
                    "nodeId": id,
                    "node": node,
                    "revisionCount": revisions.len(),
                    "revisions": revisions
                })
            } else {
                let revisions =
                    load_recent_revisions(db, limit).map_err(|e| (-32000, e.to_string()))?;
                json!({
                    "revisionCount": revisions.len(),
                    "revisions": revisions
                })
            };

            let text = serde_json::to_string_pretty(&payload).unwrap_or_default();
            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        "memory_status" => {
            let node_id = args
                .get("nodeId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .clamp(1, 50) as usize;

            let snapshot = load_graph_snapshot(db).map_err(|e| (-32000, e.to_string()))?;
            let revisions = load_recent_revisions(db, 50).map_err(|e| (-32000, e.to_string()))?;

            if let Some(id) = node_id {
                let node = snapshot.nodes.iter().find(|n| n.id == id).cloned();
                let connected_edges: Vec<_> = snapshot
                    .edges
                    .iter()
                    .filter(|e| e.source_id == id || e.target_id == id)
                    .cloned()
                    .collect();
                let node_revisions =
                    load_node_revisions(db, id).map_err(|e| (-32000, e.to_string()))?;

                let text = serde_json::to_string_pretty(&json!({
                    "activeBrainName": snapshot.active_brain_name,
                    "activeBrainPath": snapshot.active_brain_path,
                    "found": node.is_some(),
                    "node": node,
                    "connectedEdges": connected_edges,
                    "revisions": node_revisions
                }))
                .unwrap_or_default();

                return Ok(json!({
                    "content": [{ "type": "text", "text": text }]
                }));
            }

            let mut core_count = 0_usize;
            let mut semantic_count = 0_usize;
            let mut episodic_count = 0_usize;
            let mut archive_count = 0_usize;
            let mut pinned_count = 0_usize;
            let mut total_token_estimate = 0_u64;

            for node in &snapshot.nodes {
                match node.node_type {
                    NodeType::Core => core_count += 1,
                    NodeType::Semantic => semantic_count += 1,
                    NodeType::Episodic => episodic_count += 1,
                    NodeType::Archive => archive_count += 1,
                }
                if node.pinned {
                    pinned_count += 1;
                }
                total_token_estimate += node.token_estimate;
            }

            let mut sorted_nodes = snapshot.nodes.clone();
            sorted_nodes.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            let recent_nodes: Vec<Value> = sorted_nodes
                .into_iter()
                .take(limit)
                .map(|n| {
                    json!({
                        "id": n.id,
                        "title": n.title,
                        "type": n.node_type.as_str(),
                        "pinned": n.pinned,
                        "strength": n.strength,
                        "retention": n.retention,
                        "tokenEstimate": n.token_estimate
                    })
                })
                .collect();

            let text = serde_json::to_string_pretty(&json!({
                "activeBrainName": snapshot.active_brain_name,
                "activeBrainPath": snapshot.active_brain_path,
                "nodeCount": snapshot.nodes.len(),
                "edgeCount": snapshot.edges.len(),
                "revisionCount": revisions.len(),
                "pinnedCount": pinned_count,
                "countsByType": {
                    "core": core_count,
                    "semantic": semantic_count,
                    "episodic": episodic_count,
                    "archive": archive_count
                },
                "totalTokenEstimate": total_token_estimate,
                "tokensSaved": snapshot.tokens_saved,
                "recallsCount": snapshot.recalls_count,
                "recentNodes": recent_nodes
            }))
            .unwrap_or_default();

            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        "memory_update" => {
            let node_id = args
                .get("nodeId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or((-32602, "missing 'nodeId' argument".to_string()))?;

            let title = args
                .get("title")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let node_type = match args.get("nodeType").and_then(Value::as_str) {
                Some(raw) => Some(NodeType::from_db(raw).map_err(|e| (-32602, e.to_string()))?),
                None => None,
            };
            let pinned = args.get("pinned").and_then(Value::as_bool);
            let file_path = args
                .get("filePath")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let tags = args
                .get("tags")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let reason = args.get("reason").and_then(Value::as_str);

            if title.is_none()
                && content.is_none()
                && node_type.is_none()
                && pinned.is_none()
                && file_path.is_none()
                && tags.is_none()
            {
                return Err((
                    -32602,
                    "memory_update requires at least one of 'title', 'content', 'nodeType', 'pinned', 'filePath', or 'tags'".to_string(),
                ));
            }

            let (updated, revision_recorded) = update_node_with_revision(
                db,
                node_id,
                UpdateNodeInput {
                    title,
                    content,
                    node_type,
                    pinned,
                    file_path,
                    tags,
                    ..Default::default()
                },
                reason,
            )
            .map_err(|e| (-32000, e.to_string()))?;

            emitter.emit_synapse_pulse(&SynapsePulseEvent {
                query: format!("update:{}", updated.title),
                matched_node_ids: vec![updated.id.clone()],
                activated_edge_keys: Vec::new(),
                estimated_tokens_saved: 0,
                hits: Vec::new(),
                source: "mcp".to_string(),
            });

            let text = serde_json::to_string_pretty(&json!({
                "updated": true,
                "revisionRecorded": revision_recorded,
                "node": updated
            }))
            .unwrap_or_default();

            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        "memory_delete" => {
            let node_id = args
                .get("nodeId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let source_id = args
                .get("sourceId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let target_id = args
                .get("targetId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());

            if let Some(id) = node_id {
                let deleted =
                    delete_node_checked(db, id).map_err(|e| (-32000, e.to_string()))?;
                if !deleted {
                    return Err((-32000, format!("node not found: {id}")));
                }

                emitter.emit_synapse_pulse(&SynapsePulseEvent {
                    query: format!("delete:{id}"),
                    matched_node_ids: Vec::new(),
                    activated_edge_keys: Vec::new(),
                    estimated_tokens_saved: 0,
                    hits: Vec::new(),
                    source: "mcp".to_string(),
                });

                let text = serde_json::to_string_pretty(&json!({
                    "kind": "node",
                    "deleted": true,
                    "nodeId": id
                }))
                .unwrap_or_default();
                return Ok(json!({
                    "content": [{ "type": "text", "text": text }]
                }));
            }

            if let (Some(src), Some(dst)) = (source_id, target_id) {
                let relation = match args.get("relation").and_then(Value::as_str) {
                    Some(raw) => {
                        Some(EdgeRelation::from_db(raw).map_err(|e| (-32602, e.to_string()))?)
                    }
                    None => None,
                };
                let deleted_count = delete_edges_between(db, src, dst, relation)
                    .map_err(|e| (-32000, e.to_string()))?;
                if deleted_count == 0 {
                    return Err((
                        -32000,
                        format!("no matching edge found between {src} and {dst}"),
                    ));
                }

                emitter.emit_synapse_pulse(&SynapsePulseEvent {
                    query: format!("unlink:{src}->{dst}"),
                    matched_node_ids: vec![src.to_string(), dst.to_string()],
                    activated_edge_keys: Vec::new(),
                    estimated_tokens_saved: 0,
                    hits: Vec::new(),
                    source: "mcp".to_string(),
                });

                let text = serde_json::to_string_pretty(&json!({
                    "kind": "edge",
                    "deleted": true,
                    "deletedCount": deleted_count,
                    "sourceId": src,
                    "targetId": dst,
                    "relation": relation.map(|r| r.as_str())
                }))
                .unwrap_or_default();
                return Ok(json!({
                    "content": [{ "type": "text", "text": text }]
                }));
            }

            Err((
                -32602,
                "memory_delete requires 'nodeId' or both 'sourceId' and 'targetId'".to_string(),
            ))
        }
        "memory_cartridge" => handle_memory_cartridge(ctx, emitter, &args),
        "memory_project_scan" => handle_memory_project_scan(ctx, emitter, &args),
        "memory_project_overview" => handle_memory_project_overview(ctx, &args),
        other => Err((-32602, format!("Unknown tool: {other}"))),
    }
}

fn handle_memory_cartridge(
    ctx: &McpServerContext,
    emitter: &dyn PulseEmitter,
    args: &Value,
) -> Result<Value, (i64, String)> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("list")
        .trim()
        .to_lowercase();
    let project_path = args
        .get("projectPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match action.as_str() {
        "list" => {
            let active = ctx.current_db()?;
            let summary = build_registry_summary(
                &ctx.app_data_dir,
                &ctx.default_brain_path,
                active.path(),
            );
            let text = serde_json::to_string_pretty(&json!({
                "action": "list",
                "activeName": summary.active_name,
                "activePath": summary.active_path,
                "activeProjectPath": summary.active_project_path,
                "cartridgesDir": summary.cartridges_dir,
                "cartridges": summary.cartridges
            }))
            .unwrap_or_default();
            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        "create" => {
            let raw_name = args
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or((-32602, "missing 'name' argument for create".to_string()))?;
            let seed_starter = args
                .get("seedStarter")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let template_arg = args.get("template").and_then(Value::as_str);
            let template_id = if template_arg.is_some() {
                CartridgeTemplateId::from_str_opt(template_arg)
            } else if seed_starter {
                CartridgeTemplateId::Demo
            } else {
                CartridgeTemplateId::Blank
            };

            let slug = sanitize_cartridge_slug(raw_name);
            let target_dir = cartridges_folder_path(&ctx.app_data_dir);
            let mut candidate = target_dir.join(format!("{slug}.brain"));
            let mut suffix = 2_u32;
            while candidate.exists() {
                candidate = target_dir.join(format!("{slug}-{suffix}.brain"));
                suffix += 1;
            }

            let created = BrainDatabase::create_cartridge(&candidate, false)
                .map_err(|e| (-32000, e.to_string()))?;
            if template_id != CartridgeTemplateId::Blank {
                apply_cartridge_template(&created, template_id)
                    .map_err(|e| (-32000, e.to_string()))?;
            }
            {
                let mut guard = ctx
                    .db
                    .write()
                    .map_err(|_| (-32000, "database lock poisoned".to_string()))?;
                *guard = created.clone();
            }

            let mut reg = load_registry(&ctx.app_data_dir, &ctx.default_brain_path);
            record_recent_path(&mut reg, &candidate, true);
            if let Some(proj) = project_path {
                set_project_binding(&mut reg, &candidate, Some(proj));
            }
            save_registry(&ctx.app_data_dir, &reg).map_err(|e| (-32000, e.to_string()))?;

            let summary = build_registry_summary(
                &ctx.app_data_dir,
                &ctx.default_brain_path,
                created.path(),
            );
            emitter.emit_synapse_pulse(&SynapsePulseEvent {
                query: format!("cartridge:create:{}", summary.active_name),
                matched_node_ids: Vec::new(),
                activated_edge_keys: Vec::new(),
                estimated_tokens_saved: 0,
                hits: Vec::new(),
                source: "mcp".to_string(),
            });

            let text = serde_json::to_string_pretty(&json!({
                "action": "create",
                "activeName": summary.active_name,
                "activePath": summary.active_path,
                "activeProjectPath": summary.active_project_path,
                "cartridges": summary.cartridges
            }))
            .unwrap_or_default();
            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        "switch" => {
            let path_arg = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let name_arg = args
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let target_path = if let Some(p) = path_arg {
                PathBuf::from(p)
            } else if let Some(name) = name_arg {
                let reg = load_registry(&ctx.app_data_dir, &ctx.default_brain_path);
                let normalized = if name.ends_with(".brain") {
                    name.to_string()
                } else {
                    format!("{}.brain", sanitize_cartridge_slug(name))
                };
                if let Some(found) = reg.recent_paths.iter().find(|p| {
                    PathBuf::from(p)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|fname| {
                            fname.eq_ignore_ascii_case(name)
                                || fname.eq_ignore_ascii_case(&normalized)
                        })
                }) {
                    PathBuf::from(found)
                } else {
                    cartridges_folder_path(&ctx.app_data_dir).join(&normalized)
                }
            } else {
                return Err((
                    -32602,
                    "memory_cartridge switch requires 'path' or 'name'".to_string(),
                ));
            };

            let is_default = paths_equal_path(&target_path, &ctx.default_brain_path);
            let next_db = if is_default {
                BrainDatabase::open(&target_path)
            } else {
                BrainDatabase::open_cartridge(&target_path)
            }
            .map_err(|e| (-32000, e.to_string()))?;

            {
                let mut guard = ctx
                    .db
                    .write()
                    .map_err(|_| (-32000, "database lock poisoned".to_string()))?;
                *guard = next_db.clone();
            }

            let mut reg = load_registry(&ctx.app_data_dir, &ctx.default_brain_path);
            record_recent_path(&mut reg, &target_path, true);
            if let Some(proj) = project_path {
                set_project_binding(&mut reg, &target_path, Some(proj));
            }
            save_registry(&ctx.app_data_dir, &reg).map_err(|e| (-32000, e.to_string()))?;

            let summary = build_registry_summary(
                &ctx.app_data_dir,
                &ctx.default_brain_path,
                next_db.path(),
            );
            emitter.emit_synapse_pulse(&SynapsePulseEvent {
                query: format!("cartridge:switch:{}", summary.active_name),
                matched_node_ids: Vec::new(),
                activated_edge_keys: Vec::new(),
                estimated_tokens_saved: 0,
                hits: Vec::new(),
                source: "mcp".to_string(),
            });

            let text = serde_json::to_string_pretty(&json!({
                "action": "switch",
                "activeName": summary.active_name,
                "activePath": summary.active_path,
                "activeProjectPath": summary.active_project_path,
                "cartridges": summary.cartridges
            }))
            .unwrap_or_default();
            Ok(json!({
                "content": [{ "type": "text", "text": text }]
            }))
        }
        other => Err((-32602, format!("unsupported memory_cartridge action: {other}"))),
    }
}

fn handle_memory_project_scan(
    ctx: &McpServerContext,
    emitter: &dyn PulseEmitter,
    args: &Value,
) -> Result<Value, (i64, String)> {
    let db = ctx.current_db()?;
    let reg = load_registry(&ctx.app_data_dir, &ctx.default_brain_path);
    let explicit_path = args
        .get("projectPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let root_dir = explicit_path
        .or_else(|| get_project_binding(&reg, db.path()).map(PathBuf::from))
        .or_else(|| std::env::current_dir().ok())
        .ok_or((-32000, "cannot determine projectPath to scan".to_string()))?;

    let commit_to_brain = args
        .get("commitToBrain")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let report = scan_project_structure(&db, &root_dir, commit_to_brain)
        .map_err(|e| (-32000, e.to_string()))?;

    if commit_to_brain && (!report.committed_node_ids.is_empty() || !report.updated_node_ids.is_empty()) {
        let mut all_ids = report.committed_node_ids.clone();
        all_ids.extend(report.updated_node_ids.clone());
        emitter.emit_synapse_pulse(&SynapsePulseEvent {
            query: format!("project_scan:{}", report.project_name),
            matched_node_ids: all_ids,
            activated_edge_keys: Vec::new(),
            estimated_tokens_saved: 0,
            hits: Vec::new(),
            source: "mcp".to_string(),
        });
    }

    let text = serde_json::to_string_pretty(&report).unwrap_or_default();
    Ok(json!({
        "content": [{ "type": "text", "text": text }]
    }))
}

fn handle_memory_project_overview(
    ctx: &McpServerContext,
    args: &Value,
) -> Result<Value, (i64, String)> {
    let db = ctx.current_db()?;
    let snapshot = load_graph_snapshot(&db).map_err(|e| (-32000, e.to_string()))?;
    let reg = load_registry(&ctx.app_data_dir, &ctx.default_brain_path);
    let project_path = get_project_binding(&reg, db.path());
    let project_root = project_path.as_deref().map(PathBuf::from);

    let focus_raw = args
        .get("focus")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let max_tokens = args
        .get("maxTokens")
        .and_then(Value::as_u64)
        .unwrap_or(900)
        .clamp(150, 3000);

    let focus_terms: Vec<String> = focus_raw
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(|s| s.trim().trim_start_matches('#').to_string())
        .filter(|s| s.chars().count() >= 2)
        .collect();

    let node_map: std::collections::HashMap<&str, &crate::db::queries::MemoryNodeRecord> =
        snapshot.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    let mut core_count = 0_usize;
    let mut semantic_count = 0_usize;
    let mut episodic_count = 0_usize;
    let mut archive_count = 0_usize;
    for n in &snapshot.nodes {
        match n.node_type {
            NodeType::Core => core_count += 1,
            NodeType::Semantic => semantic_count += 1,
            NodeType::Episodic => episodic_count += 1,
            NodeType::Archive => archive_count += 1,
        }
    }

    let contradictions: Vec<Value> = snapshot
        .edges
        .iter()
        .filter(|e| e.relation == EdgeRelation::Contradicts)
        .take(6)
        .map(|e| {
            let src_title = node_map
                .get(e.source_id.as_str())
                .map(|n| n.title.as_str())
                .unwrap_or(e.source_id.as_str());
            let dst_title = node_map
                .get(e.target_id.as_str())
                .map(|n| n.title.as_str())
                .unwrap_or(e.target_id.as_str());
            json!({
                "newerId": e.source_id,
                "newerTitle": src_title,
                "olderId": e.target_id,
                "olderTitle": dst_title
            })
        })
        .collect();

    let stale_files = check_stale_files(&db, project_root.as_deref()).unwrap_or_default();

    let mut ranked_nodes: Vec<(&crate::db::queries::MemoryNodeRecord, i64)> = snapshot
        .nodes
        .iter()
        .filter(|n| n.node_type != NodeType::Archive)
        .map(|n| {
            let mut priority: i64 = match n.node_type {
                NodeType::Core => 100,
                NodeType::Semantic => 50,
                NodeType::Episodic => 20,
                NodeType::Archive => 0,
            };
            if n.pinned {
                priority += 40;
            }
            if n.title.starts_with("Паспорт проекта:") {
                priority += 60;
            }
            if !focus_terms.is_empty() {
                let hay = format!("{} {} {}", n.title, n.tags, n.content).to_lowercase();
                let hits = focus_terms.iter().filter(|t| hay.contains(t.as_str())).count() as i64;
                priority += hits * 45;
            }
            (n, priority)
        })
        .collect();

    ranked_nodes.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.0.updated_at.cmp(&a.0.updated_at))
    });

    let mut used_tokens = 120_u64;
    let mut key_rules: Vec<Value> = Vec::new();
    for (node, _) in ranked_nodes {
        let excerpt: String = node
            .content
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(3)
            .collect::<Vec<_>>()
            .join(" | ")
            .chars()
            .take(240)
            .collect();
        let entry_tokens = crate::db::queries::estimate_tokens(&format!("{} {}", node.title, excerpt));
        if used_tokens + entry_tokens > max_tokens && !key_rules.is_empty() {
            break;
        }
        used_tokens += entry_tokens;
        let mut obj = json!({
            "id": node.id,
            "title": node.title,
            "type": node.node_type.as_str(),
            "pinned": node.pinned,
            "summary": excerpt
        });
        if let Some(fp) = &node.file_path {
            obj["filePath"] = json!(fp);
        }
        key_rules.push(obj);
    }

    let text = serde_json::to_string_pretty(&json!({
        "activeBrainName": snapshot.active_brain_name,
        "projectPath": project_path,
        "counts": {
            "core": core_count,
            "semantic": semantic_count,
            "episodic": episodic_count,
            "archive": archive_count,
            "edges": snapshot.edges.len()
        },
        "tokensSavedTotal": snapshot.tokens_saved,
        "activeContradictions": contradictions,
        "staleFilesWarning": stale_files,
        "keyContext": key_rules,
        "overviewTokenEstimate": used_tokens
    }))
    .unwrap_or_default();

    Ok(json!({
        "content": [{ "type": "text", "text": text }]
    }))
}

fn jsonrpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

/// Runs the MCP JSON-RPC 2.0 server over `stdin`/`stdout` for headless IDE/CLI agents.
pub async fn run_stdio_server(ctx: McpServerContext) -> Result<(), std::io::Error> {
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut lines = BufReader::new(stdin).lines();
    let emitter = crate::mcp::ipc::IpcPulseEmitter::default();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(val) => handle_jsonrpc_with_context(&ctx, &emitter, val),
            Err(err) => Some(jsonrpc_error(Value::Null, -32700, &format!("Parse error: {err}"))),
        };

        if let Some(resp) = response {
            let serialized = serde_json::to_string(&resp).unwrap_or_default();
            stdout.write_all(serialized.as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }

    Ok(())
}
