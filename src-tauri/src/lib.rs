pub mod brain;
pub mod db;
pub mod mcp;

use std::path::PathBuf;
use std::sync::atomic::AtomicI64;
use std::sync::{Arc, RwLock};

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::brain::sleep::{self, SleepConsolidationReport};
use crate::db::cartridges::{
    self, build_registry_summary, cartridges_folder_path, get_project_binding, load_registry,
    paths_equal_path, record_recent_path, resolve_brain_for_cwd, sanitize_cartridge_slug,
    save_registry, set_project_binding, CartridgeRegistrySummary,
};
use crate::db::queries::{
    self, CommitNodeInput, CommitNodeResult, ContradictionFlag, EdgeRelation, GraphSnapshot,
    LinkedNodeSummary, MemoryEdgeRecord, MemoryNodeRecord, NodeRevisionRecord, RecallResult,
    UpdateNodeInput,
};
use crate::db::BrainDatabase;
use crate::mcp::installer::{self, McpClientStatus, McpInstallSummary};
use crate::mcp::ipc::{
    spawn_ipc_listener, spawn_wal_monitor, IpcPulseEmitter, NodeCommittedPayload,
};
use crate::mcp::server::{
    handle_jsonrpc_value, PulseEmitter, SynapsePulseEvent, TraceHitSummary,
};

struct AppState {
    db: Arc<RwLock<BrainDatabase>>,
    app_data_dir: PathBuf,
    default_brain_path: PathBuf,
}

impl AppState {
    fn current_db(&self) -> Result<BrainDatabase, String> {
        self.db
            .read()
            .map(|guard| guard.clone())
            .map_err(|_| "database state lock poisoned".to_string())
    }
}

struct TauriPulseEmitter {
    app: AppHandle,
}

impl PulseEmitter for TauriPulseEmitter {
    fn emit_synapse_pulse(&self, payload: &SynapsePulseEvent) {
        let _ = self.app.emit("synapse_pulse", payload);
    }

    fn emit_node_committed(
        &self,
        node: &MemoryNodeRecord,
        linked_nodes: &[LinkedNodeSummary],
        potential_contradictions: &[String],
        contradiction_flags: &[ContradictionFlag],
        source: &str,
    ) {
        let _ = self.app.emit(
            "brain://node-committed",
            &NodeCommittedPayload {
                node: node.clone(),
                linked_nodes: linked_nodes.to_vec(),
                potential_contradictions: potential_contradictions.to_vec(),
                contradiction_flags: contradiction_flags.to_vec(),
                source: source.to_string(),
            },
        );
        if !potential_contradictions.is_empty() {
            let _ = self
                .app
                .emit("brain://contradiction-detected", potential_contradictions);
        }
    }
}

#[tauri::command]
fn get_graph_snapshot(state: State<'_, AppState>) -> Result<GraphSnapshot, String> {
    let db = state.current_db()?;
    queries::load_graph_snapshot(&db).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_node_revisions(
    state: State<'_, AppState>,
    node_id: String,
) -> Result<Vec<NodeRevisionRecord>, String> {
    let db = state.current_db()?;
    queries::load_node_revisions(&db, &node_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn commit_memory_node(
    app: AppHandle,
    state: State<'_, AppState>,
    input: CommitNodeInput,
) -> Result<CommitNodeResult, String> {
    let db = state.current_db()?;
    let result = queries::commit_node(&db, input).map_err(|e| e.to_string())?;
    let emitter = TauriPulseEmitter { app };
    emitter.emit_node_committed(
        &result.node,
        &result.linked_nodes,
        &result.potential_contradictions,
        &result.contradiction_flags,
        "ui",
    );
    Ok(result)
}

#[tauri::command]
fn update_memory_node(
    state: State<'_, AppState>,
    id: String,
    patch: UpdateNodeInput,
) -> Result<MemoryNodeRecord, String> {
    let db = state.current_db()?;
    queries::update_node(&db, &id, patch).map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_memory_node(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let db = state.current_db()?;
    queries::delete_node(&db, &id).map_err(|e| e.to_string())
}

#[tauri::command]
fn link_memory_nodes(
    state: State<'_, AppState>,
    source_id: String,
    target_id: String,
    relation: EdgeRelation,
) -> Result<MemoryEdgeRecord, String> {
    let db = state.current_db()?;
    queries::link_nodes(&db, &source_id, &target_id, relation).map_err(|e| e.to_string())
}

#[tauri::command]
fn unlink_memory_nodes(
    state: State<'_, AppState>,
    source_id: String,
    target_id: String,
    relation: EdgeRelation,
) -> Result<(), String> {
    let db = state.current_db()?;
    queries::unlink_edge(&db, &source_id, &target_id, relation).map_err(|e| e.to_string())
}

#[tauri::command]
fn recall_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
    min_retention: Option<f64>,
) -> Result<RecallResult, String> {
    let db = state.current_db()?;
    let recall = queries::hybrid_recall(
        &db,
        &query,
        limit.unwrap_or(4),
        min_retention.unwrap_or(0.05),
    )
    .map_err(|e| e.to_string())?;

    if !recall.matched_node_ids.is_empty() {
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

        let emitter = TauriPulseEmitter { app };
        emitter.emit_synapse_pulse(&SynapsePulseEvent {
            query: recall.query.clone(),
            matched_node_ids: recall.matched_node_ids.clone(),
            activated_edge_keys: recall.activated_edge_keys.clone(),
            estimated_tokens_saved: recall.estimated_tokens_saved,
            hits: trace_hits,
            source: "ui".to_string(),
        });
    }

    Ok(recall)
}

#[tauri::command]
fn reinforce_memory(
    app: AppHandle,
    state: State<'_, AppState>,
    node_ids: Vec<String>,
    boost: Option<f64>,
) -> Result<Vec<MemoryNodeRecord>, String> {
    let db = state.current_db()?;
    let updated = queries::reinforce_nodes(&db, &node_ids, boost.unwrap_or(2.5))
        .map_err(|e| e.to_string())?;

    if !updated.is_empty() {
        let emitter = TauriPulseEmitter { app };
        emitter.emit_synapse_pulse(&SynapsePulseEvent {
            query: "reinforce".to_string(),
            matched_node_ids: updated.iter().map(|n| n.id.clone()).collect(),
            activated_edge_keys: Vec::new(),
            estimated_tokens_saved: 0,
            hits: Vec::new(),
            source: "ui".to_string(),
        });
    }

    Ok(updated)
}

#[tauri::command]
fn simulate_forgetting(
    state: State<'_, AppState>,
    idle_days: f64,
) -> Result<Vec<MemoryNodeRecord>, String> {
    let db = state.current_db()?;
    queries::simulate_forgetting(&db, idle_days).map_err(|e| e.to_string())
}

#[tauri::command]
fn run_sleep_consolidation(
    state: State<'_, AppState>,
) -> Result<SleepConsolidationReport, String> {
    let db = state.current_db()?;
    sleep::run_consolidation(&db).map_err(|e| e.to_string())
}

#[tauri::command]
fn mcp_jsonrpc_request(
    app: AppHandle,
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Option<Value>, String> {
    let db = state.current_db()?;
    let emitter = TauriPulseEmitter { app };
    Ok(handle_jsonrpc_value(&db, &emitter, payload))
}

#[tauri::command]
fn get_mcp_install_status(state: State<'_, AppState>) -> Result<McpInstallSummary, String> {
    let db = state.current_db()?;
    let reg = load_registry(&state.app_data_dir, &state.default_brain_path);
    let active_path = db.path().display().to_string();
    let project_path = get_project_binding(&reg, db.path());
    Ok(installer::get_all_client_statuses_with_brain(
        active_path,
        project_path,
    ))
}

#[tauri::command]
fn install_mcp_client(client_id: String) -> Result<McpClientStatus, String> {
    installer::install_client_by_id(&client_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn uninstall_mcp_client(client_id: String) -> Result<McpClientStatus, String> {
    installer::uninstall_client_by_id(&client_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn install_all_mcp_clients() -> Result<Vec<McpClientStatus>, String> {
    installer::install_all_clients().map_err(|e| e.to_string())
}

#[tauri::command]
fn export_brain_cartridge(
    state: State<'_, AppState>,
    target_path: String,
) -> Result<String, String> {
    let db = state.current_db()?;
    db.export_cartridge(&target_path)
        .map_err(|e| e.to_string())?;
    let mut reg = load_registry(&state.app_data_dir, &state.default_brain_path);
    record_recent_path(&mut reg, &PathBuf::from(&target_path), false);
    let _ = save_registry(&state.app_data_dir, &reg);
    Ok(target_path)
}

#[tauri::command]
fn import_brain_cartridge(
    app: AppHandle,
    state: State<'_, AppState>,
    source_path: String,
) -> Result<GraphSnapshot, String> {
    switch_to_cartridge_path(&app, &state, &PathBuf::from(&source_path), false)
}

#[tauri::command]
fn list_brain_cartridges(state: State<'_, AppState>) -> Result<CartridgeRegistrySummary, String> {
    let db = state.current_db()?;
    Ok(build_registry_summary(
        &state.app_data_dir,
        &state.default_brain_path,
        db.path(),
    ))
}

#[tauri::command]
fn create_brain_cartridge(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    seed_starter: Option<bool>,
) -> Result<GraphSnapshot, String> {
    let slug = sanitize_cartridge_slug(&name);
    let target_dir = cartridges_folder_path(&state.app_data_dir);
    let mut candidate = target_dir.join(format!("{slug}.brain"));
    let mut suffix = 2_u32;
    while candidate.exists() {
        candidate = target_dir.join(format!("{slug}-{suffix}.brain"));
        suffix += 1;
    }

    let created = BrainDatabase::create_cartridge(&candidate, seed_starter.unwrap_or(false))
        .map_err(|e| e.to_string())?;
    let snapshot = queries::load_graph_snapshot(&created).map_err(|e| e.to_string())?;
    {
        let mut guard = state
            .db
            .write()
            .map_err(|_| "database state lock poisoned".to_string())?;
        *guard = created;
    }
    let mut reg = load_registry(&state.app_data_dir, &state.default_brain_path);
    record_recent_path(&mut reg, &candidate, true);
    save_registry(&state.app_data_dir, &reg).map_err(|e| e.to_string())?;

    let _ = app.emit("brain://graph-synced", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn switch_brain_cartridge(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<GraphSnapshot, String> {
    let target = PathBuf::from(&path);
    let seed_if_default = paths_equal_path(&target, &state.default_brain_path);
    switch_to_cartridge_path(&app, &state, &target, seed_if_default)
}

#[tauri::command]
fn bind_cartridge_project(
    state: State<'_, AppState>,
    cartridge_path: String,
    project_path: Option<String>,
) -> Result<CartridgeRegistrySummary, String> {
    let db = state.current_db()?;
    let mut reg = load_registry(&state.app_data_dir, &state.default_brain_path);
    set_project_binding(
        &mut reg,
        &PathBuf::from(&cartridge_path),
        project_path.as_deref(),
    );
    save_registry(&state.app_data_dir, &reg).map_err(|e| e.to_string())?;
    Ok(build_registry_summary(
        &state.app_data_dir,
        &state.default_brain_path,
        db.path(),
    ))
}

#[tauri::command]
fn reset_active_brain(
    app: AppHandle,
    state: State<'_, AppState>,
    seed_starter: Option<bool>,
) -> Result<GraphSnapshot, String> {
    let db = state.current_db()?;
    db.reset(seed_starter.unwrap_or(false))
        .map_err(|e| e.to_string())?;
    let snapshot = queries::load_graph_snapshot(&db).map_err(|e| e.to_string())?;
    let _ = app.emit("brain://graph-synced", &snapshot);
    Ok(snapshot)
}

fn switch_to_cartridge_path(
    app: &AppHandle,
    state: &State<'_, AppState>,
    target: &PathBuf,
    seed_if_default: bool,
) -> Result<GraphSnapshot, String> {
    let next_db = if seed_if_default {
        BrainDatabase::open(target).map_err(|e| e.to_string())?
    } else {
        BrainDatabase::open_cartridge(target).map_err(|e| e.to_string())?
    };
    let snapshot = queries::load_graph_snapshot(&next_db).map_err(|e| e.to_string())?;
    {
        let mut guard = state
            .db
            .write()
            .map_err(|_| "database state lock poisoned".to_string())?;
        *guard = next_db;
    }

    let mut reg = load_registry(&state.app_data_dir, &state.default_brain_path);
    record_recent_path(&mut reg, target, true);
    save_registry(&state.app_data_dir, &reg).map_err(|e| e.to_string())?;

    let _ = app.emit("brain://graph-synced", &snapshot);
    Ok(snapshot)
}

pub fn default_app_data_dir_for_cli() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        return PathBuf::from(app_data).join("dev.cortexgraph.app");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("dev.cortexgraph.app");
    }
    PathBuf::from(".")
}

pub fn default_brain_path_for_cli() -> PathBuf {
    if let Some(env_brain) = std::env::var_os("CORTEXGRAPH_BRAIN") {
        let candidate = PathBuf::from(env_brain);
        if !candidate.as_os_str().is_empty() {
            return candidate;
        }
    }

    let data_dir = default_app_data_dir_for_cli();
    let default_path = data_dir.join("default.brain");
    let reg = cartridges::load_registry(&data_dir, &default_path);

    if let Ok(cwd) = std::env::current_dir() {
        if let Some(bound) = resolve_brain_for_cwd(&reg, &cwd) {
            return bound;
        }
    }

    let active = PathBuf::from(&reg.active_path);
    if active.exists() {
        active
    } else {
        default_path
    }
}

pub fn run_mcp_stdio() {
    let brain_path = default_brain_path_for_cli();
    let db = match BrainDatabase::open(&brain_path) {
        Ok(db) => db,
        Err(err) => {
            eprintln!("failed to open {}: {err}", brain_path.display());
            std::process::exit(1);
        }
    };

    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("failed to start tokio runtime: {err}");
            std::process::exit(1);
        }
    };

    if let Err(err) = rt.block_on(mcp::server::run_stdio_server(db)) {
        eprintln!("MCP stdio server error: {err}");
        std::process::exit(1);
    }
}

pub fn new_ipc_emitter() -> IpcPulseEmitter {
    IpcPulseEmitter::default()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            let default_brain_path = app_data_dir.join("default.brain");
            let mut reg = load_registry(&app_data_dir, &default_brain_path);
            let active_candidate = PathBuf::from(&reg.active_path);
            let is_default_active = paths_equal_path(&active_candidate, &default_brain_path);
            let db = if !is_default_active && active_candidate.exists() {
                BrainDatabase::open_cartridge(&active_candidate).or_else(|_| {
                    BrainDatabase::open(&default_brain_path)
                })
            } else {
                BrainDatabase::open(&default_brain_path)
            }
            .map_err(|err| {
                std::io::Error::other(format!(
                    "failed to initialize brain database at {}: {err}",
                    default_brain_path.display()
                ))
            })?;

            record_recent_path(&mut reg, db.path(), true);
            let _ = save_registry(&app_data_dir, &reg);

            let db_state = Arc::new(RwLock::new(db));
            let last_pipe_event_ms = Arc::new(AtomicI64::new(0));

            spawn_ipc_listener(
                app.handle().clone(),
                Arc::clone(&db_state),
                Arc::clone(&last_pipe_event_ms),
            );
            spawn_wal_monitor(
                app.handle().clone(),
                Arc::clone(&db_state),
                Arc::clone(&last_pipe_event_ms),
            );

            app.manage(AppState {
                db: db_state,
                app_data_dir,
                default_brain_path,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_graph_snapshot,
            get_node_revisions,
            commit_memory_node,
            update_memory_node,
            delete_memory_node,
            link_memory_nodes,
            unlink_memory_nodes,
            recall_memory,
            reinforce_memory,
            simulate_forgetting,
            run_sleep_consolidation,
            mcp_jsonrpc_request,
            get_mcp_install_status,
            install_mcp_client,
            uninstall_mcp_client,
            install_all_mcp_clients,
            export_brain_cartridge,
            import_brain_cartridge,
            list_brain_cartridges,
            create_brain_cartridge,
            switch_brain_cartridge,
            bind_cartridge_project,
            reset_active_brain
        ])
        .run(tauri::generate_context!())
        .unwrap_or_else(|err| {
            eprintln!("error while running CortexGraph Tauri application: {err}");
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::queries::NodeType;
    use crate::mcp::installer::{
        inspect_client_at_path, install_client_at_path, uninstall_client_at_path, SupportedClient,
    };
    use crate::mcp::ipc::{run_ipc_server_loop, IpcEventMessage};
    use crate::mcp::server::NoopPulseEmitter;
    use serde_json::json;

    #[test]
    fn test_db_seed_hybrid_recall_and_sleep() {
        let db = BrainDatabase::open_in_memory().expect("in-memory brain db");
        let snapshot = queries::load_graph_snapshot(&db).expect("load seed snapshot");
        assert!(snapshot.nodes.len() >= 8);
        assert!(snapshot.edges.len() >= 8);

        let recall = queries::hybrid_recall(&db, "sqlite-vec FTS5", 4, 0.05).expect("hybrid recall");
        assert!(!recall.matched_node_ids.is_empty());
        assert!(recall.matched_node_ids.iter().any(|id| id == "sem-sqlite-vec"));

        let committed = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Rust Tauri IPC".to_string(),
                content: "Подключен SQLite + sqlite-vec без внешних контейнеров".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
            },
        )
        .expect("commit node");
        assert!(!committed.created_edges.is_empty());

        let updated_nodes = queries::simulate_forgetting(&db, 40.0).expect("forgetting curve");
        assert!(updated_nodes.iter().any(|n| !n.pinned && n.retention < 0.25));

        let report = sleep::run_consolidation(&db).expect("sleep phase");
        assert!(report.archived_nodes >= 1);
    }

    #[test]
    fn test_mcp_jsonrpc_protocol() {
        let db = BrainDatabase::open_in_memory().expect("in-memory brain db");
        let emitter = NoopPulseEmitter;

        let init_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        )
        .expect("initialize response");
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "cortexgraph");

        let list_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .expect("tools/list response");
        assert_eq!(list_resp["result"]["tools"].as_array().map(Vec::len), Some(3));

        let recall_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "memory_recall",
                    "arguments": { "query": "Ebbinghaus Кривая забывания" }
                }
            }),
        )
        .expect("tools/call response");
        assert!(recall_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("matches"));
    }

    #[test]
    fn test_installer_safe_json_merge() {
        let temp_dir = std::env::temp_dir().join(format!("cg-inst-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let cfg_path = temp_dir.join("mcp.json");

        std::fs::write(
            &cfg_path,
            r#"{
  "theme": "dark",
  "mcpServers": {
    "github": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-github"]
    }
  }
}"#,
        )
        .expect("seed existing config");

        let status = install_client_at_path(
            SupportedClient::Cursor,
            &cfg_path,
            r"C:\Apps\cortexgraph.exe",
        )
        .expect("safe merge install");
        assert!(status.installed);
        assert!(status.up_to_date);

        let raw = std::fs::read_to_string(&cfg_path).expect("read merged config");
        let parsed: Value = serde_json::from_str(&raw).expect("valid merged json");
        assert_eq!(parsed["theme"], "dark");
        assert_eq!(parsed["mcpServers"]["github"]["command"], "npx");
        assert_eq!(
            parsed["mcpServers"]["cortexgraph"]["command"],
            r"C:\Apps\cortexgraph.exe"
        );

        let inspected = inspect_client_at_path(
            SupportedClient::Cursor,
            &cfg_path,
            r"C:\Apps\cortexgraph.exe",
        );
        assert!(inspected.installed);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_cartridge_vacuum_export_and_import() {
        let temp_dir = std::env::temp_dir().join(format!("cg-cart-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let src_path = temp_dir.join("source.brain");
        let export_path = temp_dir.join("backup.brain");

        let db = BrainDatabase::open(&src_path).expect("open source brain");
        queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Cartridge Test Memory".to_string(),
                content: "Проверка VACUUM INTO и импорта картриджа".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(true),
                link_to_id: None,
                relation: None,
            },
        )
        .expect("commit node");

        db.export_cartridge(&export_path).expect("export cartridge");
        assert!(export_path.exists());

        let imported = BrainDatabase::open_cartridge(&export_path).expect("import cartridge");
        let snap = queries::load_graph_snapshot(&imported).expect("load imported snapshot");
        assert!(snap.nodes.iter().any(|n| n.title == "Cartridge Test Memory"));

        drop(db);
        drop(imported);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_ipc_named_pipe_roundtrip() {
        #[cfg(windows)]
        let endpoint = format!(r"\\.\pipe\cortexgraph-test-{}", uuid::Uuid::new_v4());
        #[cfg(not(windows))]
        let endpoint = std::env::temp_dir()
            .join(format!("cortexgraph-test-{}.sock", uuid::Uuid::new_v4()))
            .display()
            .to_string();

        let (tx, rx) = std::sync::mpsc::channel::<IpcEventMessage>();
        let ep_srv = endpoint.clone();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("ipc test rt");
            rt.block_on(async move {
                let _ = run_ipc_server_loop(&ep_srv, move |msg| {
                    let _ = tx.send(msg);
                })
                .await;
            });
        });

        std::thread::sleep(std::time::Duration::from_millis(80));
        let emitter = IpcPulseEmitter::new(&endpoint);
        emitter.emit_synapse_pulse(&SynapsePulseEvent {
            query: "ipc-test".to_string(),
            matched_node_ids: vec!["core-architecture".to_string()],
            activated_edge_keys: vec!["core-architecture->sem-sqlite-vec".to_string()],
            estimated_tokens_saved: 420,
            hits: Vec::new(),
            source: "mcp".to_string(),
        });

        let received = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("receive IPC pulse message");
        match received {
            IpcEventMessage::SynapsePulse { payload } => {
                assert_eq!(payload.query, "ipc-test");
                assert_eq!(payload.estimated_tokens_saved, 420);
            }
            _ => panic!("unexpected IPC message variant"),
        }
    }

    #[test]
    fn test_contradiction_detector_preserves_revision_history() {
        let db = BrainDatabase::open_in_memory().expect("in-memory db");
        let emitter = NoopPulseEmitter;

        let first = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "API Gateway Port".to_string(),
                content: "Локальный HTTP шлюз слушает порт 3000 для REST API".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
            },
        )
        .expect("commit first rule");

        let conflict_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "memory_commit",
                    "arguments": {
                        "title": "API Gateway Port Update",
                        "content": "Заменили порт 3000 на 8080 для локального шлюза REST API",
                        "nodeType": "semantic"
                    }
                }
            }),
        )
        .expect("mcp commit response");

        let text = conflict_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("tool text");
        let parsed: Value = serde_json::from_str(text).expect("parse commit tool json");
        assert_eq!(parsed["hasContradiction"], true);
        assert!(parsed["contradictionFlags"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()));

        // Verify previous node was NOT deleted or overwritten, and revision history was recorded
        let revisions = queries::load_node_revisions(&db, &first.node.id).expect("load revisions");
        assert!(!revisions.is_empty());
        assert_eq!(revisions[0].previous_title, "API Gateway Port");

        let snap = queries::load_graph_snapshot(&db).expect("snapshot");
        assert!(snap.nodes.iter().any(|n| n.id == first.node.id));
        assert!(snap
            .edges
            .iter()
            .any(|e| e.target_id == first.node.id && e.relation == EdgeRelation::Contradicts));
    }

    #[test]
    fn test_sleep_consolidation_merges_synapses_and_saves_tokens() {
        let db = BrainDatabase::open_in_memory().expect("in-memory db");

        // Create two near-duplicate semantic nodes and one peer node
        let peer = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Target Peer Anchor".to_string(),
                content: "Опорный узел архитектуры для проверки переноса синапсов".to_string(),
                node_type: NodeType::Core,
                pinned: Some(true),
                link_to_id: None,
                relation: None,
            },
        )
        .expect("commit peer");

        let winner = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Cache Strategy".to_string(),
                content: "Кэширование эмбеддингов в оперативной памяти #perf".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: Some(peer.node.id.clone()),
                relation: Some(EdgeRelation::DependsOn),
            },
        )
        .expect("commit winner");

        // Boost winner strength so it deterministically survives deduplication
        queries::reinforce_nodes(&db, &[winner.node.id.clone()], 4.0).expect("reinforce winner");

        let duplicate = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Cache Strategy".to_string(),
                content: "Кэширование эмбеддингов в оперативной памяти #cache\nДоп. контекст: LRU 256 записей".to_string(),
                node_type: NodeType::Episodic,
                pinned: Some(false),
                link_to_id: Some(peer.node.id.clone()),
                relation: Some(EdgeRelation::DependsOn),
            },
        )
        .expect("commit duplicate");

        // Add an incoming edge to duplicate from core-architecture
        queries::link_nodes(
            &db,
            "core-architecture",
            &duplicate.node.id,
            EdgeRelation::RelatesTo,
        )
        .expect("link core -> duplicate");

        let report = sleep::run_consolidation(&db).expect("run sleep consolidation");
        assert!(report.merged_duplicates >= 1);
        assert!(report.relinked_edges >= 1);
        assert!(report.tokens_saved_estimate > 0);

        let snap = queries::load_graph_snapshot(&db).expect("snapshot after sleep");
        // Duplicate node removed, winner preserved with merged content
        assert!(!snap.nodes.iter().any(|n| n.id == duplicate.node.id));
        let survivor = snap
            .nodes
            .iter()
            .find(|n| n.id == winner.node.id)
            .expect("winner survived");
        assert!(survivor.content.contains("LRU 256 записей"));
        assert!(survivor.content.contains("#perf"));

        // Incoming synapse core-architecture -> duplicate was transferred onto winner
        assert!(snap.edges.iter().any(|e| {
            e.source_id == "core-architecture"
                && e.target_id == winner.node.id
                && e.relation == EdgeRelation::RelatesTo
        }));

        // Overlapping DependsOn synapse weight was merged/boosted instead of dropped
        let merged_edge = snap
            .edges
            .iter()
            .find(|e| {
                e.source_id == winner.node.id
                    && e.target_id == peer.node.id
                    && e.relation == EdgeRelation::DependsOn
            })
            .expect("merged DependsOn edge present");
        assert!(merged_edge.fire_count >= 2);
    }

    #[test]
    fn test_cartridge_profiles_create_switch_and_reset() {
        let temp_dir = std::env::temp_dir().join(format!("cg-prof-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let default_path = temp_dir.join("default.brain");
        let custom_path = cartridges_folder_path(&temp_dir).join("agent-alpha.brain");

        let default_db = BrainDatabase::open(&default_path).expect("open default");
        let blank_db = BrainDatabase::create_cartridge(&custom_path, false).expect("create blank");
        let blank_snap = queries::load_graph_snapshot(&blank_db).expect("load blank");
        assert_eq!(blank_snap.nodes.len(), 0);
        assert_eq!(blank_snap.tokens_saved, 0);

        queries::commit_node(
            &blank_db,
            CommitNodeInput {
                title: "Agent Alpha Rule".to_string(),
                content: "Изолированный картридж памяти".to_string(),
                node_type: NodeType::Core,
                pinned: Some(true),
                link_to_id: None,
                relation: None,
            },
        )
        .expect("commit into blank");

        let mut reg = load_registry(&temp_dir, &default_path);
        record_recent_path(&mut reg, &custom_path, true);
        save_registry(&temp_dir, &reg).expect("save registry");

        let summary = build_registry_summary(&temp_dir, &default_path, &custom_path);
        assert_eq!(summary.active_name, "agent-alpha.brain");
        assert_eq!(summary.cartridges.len(), 2);
        assert!(summary
            .cartridges
            .iter()
            .any(|c| c.name == "agent-alpha.brain" && c.is_active && c.node_count == 1));

        blank_db.reset(false).expect("reset blank completely");
        let after_reset = queries::load_graph_snapshot(&blank_db).expect("load after reset");
        assert_eq!(after_reset.nodes.len(), 0);
        assert_eq!(after_reset.edges.len(), 0);

        default_db.reset(true).expect("reset default with starter");
        let after_seed_reset = queries::load_graph_snapshot(&default_db).expect("load seeded");
        assert!(after_seed_reset.nodes.len() >= 8);
        assert!(after_seed_reset.tokens_saved > 0);

        drop(blank_db);
        drop(default_db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_installer_honest_connected_status_and_uninstall() {
        let temp_dir = std::env::temp_dir().join(format!("cg-uninst-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let cfg_path = temp_dir.join("mcp.json");
        let fake_exe = temp_dir.join("cortexgraph.exe");
        std::fs::write(&fake_exe, b"stub").expect("create fake exe");
        let exe_str = fake_exe.display().to_string();

        // Missing config is never connected
        let missing = inspect_client_at_path(SupportedClient::Cursor, &cfg_path, &exe_str);
        assert!(!missing.config_exists);
        assert!(!missing.installed);
        assert!(!missing.connected);

        // Install creates valid entry pointing to existing exe -> connected
        let installed = install_client_at_path(SupportedClient::Cursor, &cfg_path, &exe_str)
            .expect("install client");
        assert!(installed.installed);
        assert!(installed.up_to_date);
        assert!(installed.connected);
        assert!(installed.configured_binary_exists);

        // Different target binary path -> installed, but NOT up_to_date and NOT connected
        let other_exe = temp_dir.join("other-cortexgraph.exe");
        let stale = inspect_client_at_path(
            SupportedClient::Cursor,
            &cfg_path,
            &other_exe.display().to_string(),
        );
        assert!(stale.installed);
        assert!(!stale.up_to_date);
        assert!(!stale.connected);

        // Uninstall removes cortexgraph cleanly
        let uninstalled = uninstall_client_at_path(SupportedClient::Cursor, &cfg_path, &exe_str)
            .expect("uninstall client");
        assert!(!uninstalled.installed);
        assert!(!uninstalled.connected);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_smart_autolink_and_mcp_commit_response() {
        let db = BrainDatabase::open_in_memory().expect("in-memory db");
        let emitter = NoopPulseEmitter;

        let resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 42,
                "method": "tools/call",
                "params": {
                    "name": "memory_commit",
                    "arguments": {
                        "title": "Fix sqlite-vec FTS5 query crash",
                        "content": "Исправили ошибку в sqlite-vec и FTS5 поиске для CortexGraph",
                        "nodeType": "episodic"
                    }
                }
            }),
        )
        .expect("mcp commit response");

        let text = resp["result"]["content"][0]["text"]
            .as_str()
            .expect("tool text");
        let parsed: Value = serde_json::from_str(text).expect("parse json");
        let linked = parsed["linkedNodes"].as_array().expect("linkedNodes array");
        assert!(!linked.is_empty());
        assert!(linked.iter().any(|item| item["relation"] == "fixes"));
        assert!(parsed["summary"].as_str().is_some_and(|s| !s.is_empty()));
    }

    #[test]
    fn test_legacy_edges_check_migration_supports_fixes_and_part_of() {
        let temp_dir = std::env::temp_dir().join(format!("cg-mig-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let db_path = temp_dir.join("legacy.brain");

        {
            let conn = rusqlite::Connection::open(&db_path).expect("open legacy sqlite");
            conn.execute_batch(
                r#"
                CREATE TABLE nodes (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    content TEXT NOT NULL,
                    node_type TEXT NOT NULL CHECK(node_type IN ('core', 'semantic', 'episodic', 'archive')),
                    pinned INTEGER NOT NULL DEFAULT 0,
                    strength REAL NOT NULL DEFAULT 1.0,
                    retention REAL NOT NULL DEFAULT 1.0,
                    access_count INTEGER NOT NULL DEFAULT 1,
                    token_estimate INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    last_accessed_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE edges (
                    source_id TEXT NOT NULL,
                    target_id TEXT NOT NULL,
                    relation TEXT NOT NULL CHECK(relation IN ('relates_to', 'depends_on', 'contradicts', 'derived_from')),
                    weight REAL NOT NULL DEFAULT 0.5,
                    fire_count INTEGER NOT NULL DEFAULT 1,
                    last_fired_at INTEGER NOT NULL,
                    PRIMARY KEY (source_id, target_id, relation)
                );
                "#,
            )
            .expect("seed legacy schema");
        }

        let db = BrainDatabase::open(&db_path).expect("open and migrate legacy db");
        let edge = queries::link_nodes(&db, "core-architecture", "sem-sqlite-vec", EdgeRelation::Fixes)
            .expect("insert fixes edge after migration");
        assert_eq!(edge.relation, EdgeRelation::Fixes);

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_delete_node_preserves_remaining_vector_and_fts_indices() {
        let db = BrainDatabase::open_in_memory().expect("in-memory db");
        let before_snapshot = queries::load_graph_snapshot(&db).expect("initial snapshot");
        let initial_count = before_snapshot.nodes.len() as i64;

        let committed = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Ephemeral Delete Probe".to_string(),
                content: "Unique marker ephemeral_delete_probe_xyz for SQLite vector and FTS5 test"
                    .to_string(),
                node_type: NodeType::Episodic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
            },
        )
        .expect("commit temporary node");

        queries::delete_node(&db, &committed.node.id).expect("delete temporary node");

        // Verify indices remain populated for all remaining nodes and cleared for the deleted node
        db.with_conn(|conn| {
            let vec_count: i64 =
                conn.query_row("SELECT COUNT(*) FROM vec_nodes", [], |row| row.get(0))
                    .expect("count vec_nodes");
            let fts_count: i64 =
                conn.query_row("SELECT COUNT(*) FROM fts_nodes", [], |row| row.get(0))
                    .expect("count fts_nodes");
            assert_eq!(vec_count, initial_count);
            assert_eq!(fts_count, initial_count);

            let deleted_vec: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM vec_nodes WHERE node_id = ?1",
                    [&committed.node.id],
                    |row| row.get(0),
                )
                .expect("check deleted vec_nodes");
            let deleted_fts: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM fts_nodes WHERE node_id = ?1",
                    [&committed.node.id],
                    |row| row.get(0),
                )
                .expect("check deleted fts_nodes");
            assert_eq!(deleted_vec, 0);
            assert_eq!(deleted_fts, 0);

            // Verify direct FTS5 MATCH still finds surviving nodes
            let fts_hit: String = conn
                .query_row(
                    "SELECT node_id FROM fts_nodes WHERE fts_nodes MATCH 'FTS5' LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .expect("fts5 search after delete");
            assert_ne!(fts_hit, committed.node.id);
            Ok(())
        })
        .expect("verify db index tables");

        // Verify direct vector KNN query still finds surviving nodes
        let query_vec = db
            .embedder()
            .embed_text("SQLite sqlite-vec FTS5")
            .expect("embed query");
        let query_bytes: Vec<u8> = query_vec.iter().flat_map(|v| v.to_le_bytes()).collect();
        db.with_conn(|conn| {
            let knn_hit: String = conn
                .query_row(
                    "SELECT node_id FROM vec_nodes WHERE embedding MATCH ?1 AND k = 1 ORDER BY distance",
                    [query_bytes],
                    |row| row.get(0),
                )
                .expect("vector knn search after delete");
            assert_ne!(knn_hit, committed.node.id);
            Ok(())
        })
        .expect("verify vector knn");

        // Verify hybrid recall still surfaces surviving nodes and excludes the deleted node
        let recall = queries::hybrid_recall(&db, "sqlite-vec FTS5", 4, 0.05)
            .expect("hybrid recall after delete");
        assert!(recall.matched_node_ids.iter().any(|id| id == "sem-sqlite-vec"));
        assert!(!recall
            .matched_node_ids
            .iter()
            .any(|id| id == &committed.node.id));
    }
}
