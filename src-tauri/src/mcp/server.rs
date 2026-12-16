use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::db::queries::{
    commit_node, hybrid_recall, reinforce_nodes, CommitNodeInput, ContradictionFlag, EdgeRelation,
    NodeType, RecallResult,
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
}

pub trait PulseEmitter: Send + Sync {
    fn emit_synapse_pulse(&self, payload: &SynapsePulseEvent);
    fn emit_node_committed(
        &self,
        node: &crate::db::queries::MemoryNodeRecord,
        potential_contradictions: &[String],
        contradiction_flags: &[ContradictionFlag],
    );
}

#[derive(Debug, Default)]
pub struct NoopPulseEmitter;

impl PulseEmitter for NoopPulseEmitter {
    fn emit_synapse_pulse(&self, _payload: &SynapsePulseEvent) {}
    fn emit_node_committed(
        &self,
        _node: &crate::db::queries::MemoryNodeRecord,
        _potential_contradictions: &[String],
        _contradiction_flags: &[ContradictionFlag],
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
                    "description": "Hybrid RRF search across CortexGraph (vector + FTS5 + 1-2 hop synapse graph) returning compact memory nodes.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "query": { "type": "string" },
                            "limit": { "type": "integer", "minimum": 1, "maximum": 20, "default": 4 },
                            "minRetention": { "type": "number", "minimum": 0.0, "maximum": 1.0, "default": 0.1 }
                        },
                        "required": ["query"]
                    }
                },
                {
                    "name": "memory_commit",
                    "description": "Commit a new memory neuron to default.brain, auto-link to similar nodes, and detect potential contradictions.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "title": { "type": "string" },
                            "content": { "type": "string" },
                            "nodeType": { "type": "string", "enum": ["core", "semantic", "episodic"], "default": "semantic" },
                            "pinned": { "type": "boolean", "default": false }
                        },
                        "required": ["title", "content"]
                    }
                },
                {
                    "name": "memory_reinforce",
                    "description": "Reinforce useful memory nodes and connected synapses (Ebbinghaus + Hebbian plasticity).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "nodeIds": {
                                "type": "array",
                                "items": { "type": "string" }
                            },
                            "boost": { "type": "number", "default": 2.5 }
                        },
                        "required": ["nodeIds"]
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

            let result = commit_node(
                db,
                CommitNodeInput {
                    title,
                    content,
                    node_type,
                    pinned,
                    link_to_id: None,
                    relation: Some(EdgeRelation::RelatesTo),
                },
            )
            .map_err(|e| (-32000, e.to_string()))?;

            emitter.emit_node_committed(
                &result.node,
                &result.potential_contradictions,
                &result.contradiction_flags,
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
                });
            }

            let text = serde_json::to_string_pretty(&json!({
                "node": result.node,
                "createdEdges": result.created_edges,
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
