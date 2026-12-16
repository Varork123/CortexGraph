use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::brain::sleep;
use crate::db::queries::{
    commit_node, hybrid_recall, load_graph_snapshot, load_node_by_id, load_node_revisions,
    load_recent_revisions, reinforce_nodes, CommitNodeInput, ContradictionFlag, EdgeRelation,
    LinkedNodeSummary, NodeType, RecallResult,
};
use crate::db::BrainDatabase;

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

/// Processes a single MCP JSON-RPC 2.0 request and returns an optional response
/// (`None` for notifications).
pub fn handle_jsonrpc_value(
    db: &BrainDatabase,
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
                }
            ]
        })),
        "tools/call" => handle_tools_call(db, emitter, &req.params),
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
    db: &BrainDatabase,
    emitter: &dyn PulseEmitter,
    params: &Value,
) -> Result<Value, (i64, String)> {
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

            let recall: RecallResult =
                hybrid_recall(db, query, limit, min_retention).map_err(|e| (-32000, e.to_string()))?;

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
                    json!({
                        "id": h.node.id,
                        "title": h.node.title,
                        "type": h.node.node_type.as_str(),
                        "retention": h.node.retention,
                        "hop": h.hop,
                        "score": h.score,
                        "content": h.node.content,
                    })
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

            let result = commit_node(
                db,
                CommitNodeInput {
                    title,
                    content,
                    node_type,
                    pinned,
                    link_to_id,
                    relation,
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
        other => Err((-32602, format!("Unknown tool: {other}"))),
    }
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
pub async fn run_stdio_server(db: BrainDatabase) -> Result<(), std::io::Error> {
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
            Ok(val) => handle_jsonrpc_value(&db, &emitter, val),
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
