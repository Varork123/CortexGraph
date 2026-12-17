pub mod brain;
pub mod db;
pub mod mcp;

use std::path::PathBuf;
use std::sync::atomic::AtomicI64;
use std::sync::{Arc, RwLock};

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::brain::scanner::{self, ProjectScanReport};
use crate::brain::sleep::{self, SleepConsolidationReport};
use crate::db::cartridges::{
    self, build_registry_summary, cartridges_folder_path, get_project_binding, load_registry,
    paths_equal_path, record_recent_path, resolve_brain_for_cwd, sanitize_cartridge_slug,
    save_registry, set_project_binding, CartridgeRegistrySummary,
};
use crate::db::importer::{self, ObsidianImportReport};
use crate::db::queries::{
    self, BrainHealthReport, CommitNodeInput, CommitNodeResult, ContradictionFlag, EdgeRelation,
    GraphSnapshot, LinkedNodeSummary, MemoryEdgeRecord, MemoryNodeRecord, NodeRevisionRecord,
    NodeType, RecallResult, UpdateNodeInput,
};
use crate::db::snapshots::{self, BrainSnapshotInfo};
use crate::db::templates::{self, CartridgeTemplateId, CartridgeTemplateInfo};
use crate::db::BrainDatabase;
use crate::mcp::installer::{self, McpClientStatus, McpInstallSummary};
use crate::mcp::ipc::{
    spawn_ipc_listener, spawn_wal_monitor, IpcPulseEmitter, NodeCommittedPayload,
};
use crate::mcp::server::{
    handle_jsonrpc_with_context, McpServerContext, PulseEmitter, SynapsePulseEvent,
    TraceHitSummary,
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

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UiPreferences {
    #[serde(default)]
    pub onboarding_completed: bool,
}

fn ui_preferences_path(app_data_dir: &std::path::Path) -> PathBuf {
    app_data_dir.join("ui_preferences.json")
}

pub fn load_ui_preferences(app_data_dir: &std::path::Path) -> UiPreferences {
    let path = ui_preferences_path(app_data_dir);
    if let Ok(raw) = std::fs::read_to_string(&path) {
        let cleaned = raw.trim_start_matches('\u{FEFF}').trim();
        if let Ok(parsed) = serde_json::from_str::<UiPreferences>(cleaned) {
            return parsed;
        }
    }
    UiPreferences::default()
}

pub fn save_ui_preferences(
    app_data_dir: &std::path::Path,
    prefs: &UiPreferences,
) -> Result<(), String> {
    let path = ui_preferences_path(app_data_dir);
    let json = serde_json::to_string_pretty(prefs).map_err(|e| e.to_string())?;
    db::atomic_write_string(&path, &format!("{json}\n")).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_ui_preferences(state: State<'_, AppState>) -> Result<UiPreferences, String> {
    Ok(load_ui_preferences(&state.app_data_dir))
}

#[tauri::command]
fn set_onboarding_completed(
    state: State<'_, AppState>,
    completed: bool,
) -> Result<UiPreferences, String> {
    let mut prefs = load_ui_preferences(&state.app_data_dir);
    prefs.onboarding_completed = completed;
    save_ui_preferences(&state.app_data_dir, &prefs)?;
    Ok(prefs)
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
    focus: Option<String>,
) -> Result<RecallResult, String> {
    let db = state.current_db()?;
    let reg = load_registry(&state.app_data_dir, &state.default_brain_path);
    let project_root = get_project_binding(&reg, db.path()).map(PathBuf::from);
    let focus_tags: Vec<String> = focus
        .unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let recall = queries::hybrid_recall_with_options(
        &db,
        &query,
        limit.unwrap_or(4),
        min_retention.unwrap_or(0.05),
        if focus_tags.is_empty() {
            None
        } else {
            Some(&focus_tags)
        },
        project_root.as_deref(),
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
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SleepConsolidationReport, String> {
    let db = state.current_db()?;
    let report = sleep::run_consolidation(&db).map_err(|e| e.to_string())?;
    if let Ok(snapshot) = queries::load_graph_snapshot(&db) {
        let _ = app.emit("brain://graph-synced", &snapshot);
    }
    Ok(report)
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RestoreSnapshotResult {
    restored_snapshot: BrainSnapshotInfo,
    snapshot: GraphSnapshot,
}

#[tauri::command]
fn get_brain_health(state: State<'_, AppState>) -> Result<BrainHealthReport, String> {
    let db = state.current_db()?;
    let reg = load_registry(&state.app_data_dir, &state.default_brain_path);
    let project_root = get_project_binding(&reg, db.path()).map(PathBuf::from);
    let snap_dir = snapshots::snapshots_dir_for_app(&state.app_data_dir, db.path());
    let snaps = snapshots::list_snapshots_in_dir(&snap_dir, &db.display_name());
    queries::compute_brain_health(&db, project_root.as_deref(), snaps.len())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn verify_node_file(
    app: AppHandle,
    state: State<'_, AppState>,
    node_id: String,
) -> Result<MemoryNodeRecord, String> {
    let db = state.current_db()?;
    let reg = load_registry(&state.app_data_dir, &state.default_brain_path);
    let project_root = get_project_binding(&reg, db.path()).map(PathBuf::from);
    let updated = queries::verify_node_file_freshness(&db, &node_id, project_root.as_deref())
        .map_err(|e| e.to_string())?;
    if let Ok(snapshot) = queries::load_graph_snapshot(&db) {
        let _ = app.emit("brain://graph-synced", &snapshot);
    }
    Ok(updated)
}

#[tauri::command]
fn scan_project_structure(
    app: AppHandle,
    state: State<'_, AppState>,
    folder_path: Option<String>,
    commit_to_brain: Option<bool>,
) -> Result<ProjectScanReport, String> {
    let db = state.current_db()?;
    let mut reg = load_registry(&state.app_data_dir, &state.default_brain_path);
    let target_dir = folder_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| get_project_binding(&reg, db.path()).map(PathBuf::from))
        .ok_or_else(|| "Не выбрана папка проекта для сканирования".to_string())?;

    let commit = commit_to_brain.unwrap_or(true);
    let report = scanner::scan_project_structure(&db, &target_dir, commit)
        .map_err(|e| e.to_string())?;

    if get_project_binding(&reg, db.path()).is_none() {
        set_project_binding(&mut reg, db.path(), Some(&target_dir.display().to_string()));
        let _ = save_registry(&state.app_data_dir, &reg);
    }

    if commit {
        if let Ok(snapshot) = queries::load_graph_snapshot(&db) {
            let _ = app.emit("brain://graph-synced", &snapshot);
        }
    }
    Ok(report)
}

#[tauri::command]
fn create_brain_snapshot(
    state: State<'_, AppState>,
    reason: Option<String>,
) -> Result<BrainSnapshotInfo, String> {
    let db = state.current_db()?;
    let snap_dir = snapshots::snapshots_dir_for_app(&state.app_data_dir, db.path());
    snapshots::create_snapshot_in_dir(&db, &snap_dir, reason.as_deref().unwrap_or("manual"))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_brain_snapshots(state: State<'_, AppState>) -> Result<Vec<BrainSnapshotInfo>, String> {
    let db = state.current_db()?;
    let snap_dir = snapshots::snapshots_dir_for_app(&state.app_data_dir, db.path());
    Ok(snapshots::list_snapshots_in_dir(
        &snap_dir,
        &db.display_name(),
    ))
}

#[tauri::command]
fn restore_brain_snapshot(
    app: AppHandle,
    state: State<'_, AppState>,
    snapshot_path: String,
) -> Result<RestoreSnapshotResult, String> {
    let db = state.current_db()?;
    let snap_dir = snapshots::snapshots_dir_for_app(&state.app_data_dir, db.path());
    let restored_snapshot =
        snapshots::restore_snapshot_from_path(&db, &PathBuf::from(&snapshot_path), Some(&snap_dir))
            .map_err(|e| e.to_string())?;
    let snapshot = queries::load_graph_snapshot(&db).map_err(|e| e.to_string())?;
    let _ = app.emit("brain://graph-synced", &snapshot);
    Ok(RestoreSnapshotResult {
        restored_snapshot,
        snapshot,
    })
}

#[tauri::command]
fn bulk_update_memory_nodes(
    app: AppHandle,
    state: State<'_, AppState>,
    node_ids: Vec<String>,
    node_type: Option<NodeType>,
    pinned: Option<bool>,
) -> Result<GraphSnapshot, String> {
    let db = state.current_db()?;
    queries::bulk_update_nodes(&db, &node_ids, node_type, pinned).map_err(|e| e.to_string())?;
    let snapshot = queries::load_graph_snapshot(&db).map_err(|e| e.to_string())?;
    let _ = app.emit("brain://graph-synced", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn bulk_delete_memory_nodes(
    app: AppHandle,
    state: State<'_, AppState>,
    node_ids: Vec<String>,
) -> Result<GraphSnapshot, String> {
    let db = state.current_db()?;
    queries::bulk_delete_nodes(&db, &node_ids).map_err(|e| e.to_string())?;
    let snapshot = queries::load_graph_snapshot(&db).map_err(|e| e.to_string())?;
    let _ = app.emit("brain://graph-synced", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn list_cartridge_templates() -> Vec<CartridgeTemplateInfo> {
    templates::list_cartridge_templates()
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ObsidianImportCommandResult {
    report: ObsidianImportReport,
    snapshot: GraphSnapshot,
}

#[tauri::command]
fn mcp_jsonrpc_request(
    app: AppHandle,
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Option<Value>, String> {
    let ctx = McpServerContext {
        db: Arc::clone(&state.db),
        app_data_dir: state.app_data_dir.clone(),
        default_brain_path: state.default_brain_path.clone(),
    };
    let emitter = TauriPulseEmitter { app };
    Ok(handle_jsonrpc_with_context(&ctx, &emitter, payload))
}

#[tauri::command]
fn import_obsidian_vault(
    app: AppHandle,
    state: State<'_, AppState>,
    folder_path: String,
) -> Result<ObsidianImportCommandResult, String> {
    let db = state.current_db()?;
    let report = importer::import_obsidian_vault(&db, &PathBuf::from(&folder_path))
        .map_err(|e| e.to_string())?;
    let snapshot = queries::load_graph_snapshot(&db).map_err(|e| e.to_string())?;
    let _ = app.emit("brain://graph-synced", &snapshot);
    Ok(ObsidianImportCommandResult { report, snapshot })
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
    template_id: Option<String>,
) -> Result<GraphSnapshot, String> {
    let slug = sanitize_cartridge_slug(&name);
    let target_dir = cartridges_folder_path(&state.app_data_dir);
    let mut candidate = target_dir.join(format!("{slug}.brain"));
    let mut suffix = 2_u32;
    while candidate.exists() {
        candidate = target_dir.join(format!("{slug}-{suffix}.brain"));
        suffix += 1;
    }

    let chosen_template = if template_id.is_some() {
        CartridgeTemplateId::from_str_opt(template_id.as_deref())
    } else if seed_starter.unwrap_or(false) {
        CartridgeTemplateId::Demo
    } else {
        CartridgeTemplateId::Blank
    };

    let created = BrainDatabase::create_cartridge(&candidate, false).map_err(|e| e.to_string())?;
    if chosen_template != CartridgeTemplateId::Blank {
        templates::apply_cartridge_template(&created, chosen_template)
            .map_err(|e| e.to_string())?;
    }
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

pub fn open_brain_for_mcp(
    brain_path: &std::path::Path,
    default_brain_path: &std::path::Path,
) -> Result<BrainDatabase, db::DbError> {
    if paths_equal_path(brain_path, default_brain_path) {
        BrainDatabase::open(brain_path)
    } else if brain_path.exists() {
        BrainDatabase::open_cartridge(brain_path)
    } else {
        BrainDatabase::create_cartridge(brain_path, false)
    }
}

pub fn run_mcp_stdio() {
    let data_dir = default_app_data_dir_for_cli();
    let default_path = data_dir.join("default.brain");
    let brain_path = default_brain_path_for_cli();
    let db = match open_brain_for_mcp(&brain_path, &default_path) {
        Ok(db) => db,
        Err(err) => {
            eprintln!("failed to open {}: {err}", brain_path.display());
            std::process::exit(1);
        }
    };

    let ctx = McpServerContext {
        db: Arc::new(RwLock::new(db)),
        app_data_dir: data_dir,
        default_brain_path: default_path,
    };

    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("failed to start tokio runtime: {err}");
            std::process::exit(1);
        }
    };

    if let Err(err) = rt.block_on(mcp::server::run_stdio_server(ctx)) {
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
            reset_active_brain,
            import_obsidian_vault,
            get_ui_preferences,
            set_onboarding_completed,
            get_brain_health,
            verify_node_file,
            scan_project_structure,
            create_brain_snapshot,
            list_brain_snapshots,
            restore_brain_snapshot,
            bulk_update_memory_nodes,
            bulk_delete_memory_nodes,
            list_cartridge_templates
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
    use crate::mcp::server::{handle_jsonrpc_value, NoopPulseEmitter};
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
                ..Default::default()            },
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
        assert_eq!(list_resp["result"]["tools"].as_array().map(Vec::len), Some(11));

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
                ..Default::default()            },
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
                ..Default::default()            },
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
                ..Default::default()            },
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
                ..Default::default()            },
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
                ..Default::default()            },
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
                ..Default::default()            },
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
        assert_eq!(after_seed_reset.tokens_saved, 0);
        assert_eq!(after_seed_reset.recalls_count, 0);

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
                ..Default::default()            },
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

    #[test]
    fn test_open_brain_for_mcp_preserves_empty_custom_cartridge() {
        let temp_dir = std::env::temp_dir().join(format!("cg-mcp-empty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let default_path = temp_dir.join("default.brain");
        let empty_existing_path = temp_dir.join("custom-empty.brain");
        let fresh_custom_path = temp_dir.join("custom-new.brain");

        // 1. Existing empty custom cartridge stays 0 nodes when opened by MCP stdio
        let created = BrainDatabase::create_cartridge(&empty_existing_path, false)
            .expect("create blank custom cartridge");
        drop(created);

        let reopened = open_brain_for_mcp(&empty_existing_path, &default_path)
            .expect("open blank custom cartridge via MCP helper");
        let emitter = NoopPulseEmitter;
        let _ = handle_jsonrpc_value(
            &reopened,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "memory_recall", "arguments": { "query": "CortexGraph" } }
            }),
        );
        let snap_existing = queries::load_graph_snapshot(&reopened).expect("snapshot existing");
        assert_eq!(snap_existing.nodes.len(), 0);
        drop(reopened);

        // 2. Non-existent custom path is also initialized clean without starter nodes
        let created_via_mcp = open_brain_for_mcp(&fresh_custom_path, &default_path)
            .expect("create clean custom cartridge via MCP helper");
        let snap_fresh = queries::load_graph_snapshot(&created_via_mcp).expect("snapshot fresh");
        assert_eq!(snap_fresh.nodes.len(), 0);
        drop(created_via_mcp);

        // 3. Default brain still seeds starter nodes when blank
        let default_db = open_brain_for_mcp(&default_path, &default_path).expect("open default");
        let snap_default = queries::load_graph_snapshot(&default_db).expect("snapshot default");
        assert!(snap_default.nodes.len() >= 8);
        drop(default_db);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_load_registry_handles_utf8_bom() {
        let temp_dir = std::env::temp_dir().join(format!("cg-bom-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let default_path = temp_dir.join("default.brain");
        let custom_path = temp_dir.join("roblox.brain");

        let payload = json!({
            "activePath": custom_path.display().to_string(),
            "recentPaths": [
                custom_path.display().to_string(),
                default_path.display().to_string()
            ],
            "projectBindings": {
                custom_path.display().to_string(): "D:\\Projects\\sample-project"
            }
        });
        let bom_json = format!("\u{FEFF}{}", serde_json::to_string_pretty(&payload).unwrap());
        std::fs::write(cartridges::registry_file_path(&temp_dir), bom_json)
            .expect("write BOM registry");

        let reg = load_registry(&temp_dir, &default_path);
        assert_eq!(reg.recent_paths.len(), 2);
        assert_eq!(
            get_project_binding(&reg, &custom_path).as_deref(),
            Some("D:\\Projects\\sample-project")
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_numeric_thousands_do_not_trigger_false_contradiction() {
        let temp_dir = std::env::temp_dir().join(format!("cg-num-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let db_path = temp_dir.join("num.brain");
        let db = BrainDatabase::create_cartridge(&db_path, false).expect("create clean db");

        // Unrelated domain configs with `80,000` vs `950, 30, 120, 10, 50` must NOT conflict
        queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Rebirth Ladder & Persistent Perks".to_string(),
                content: "CombatConfig.GetRebirthCost scales from 80,000 Aether to 360B; RebirthPerks cost 1..5 tokens.".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("commit rebirth");

        let pets = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Pet Eggs, Pity System & 120-Form Codex".to_string(),
                content: "PetsConfig defines 5 eggs (950 Aether), 30 pets x 4 Tiers = 120 forms, EggPity at 10 Epic+ and 50 Mythic.".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("commit pets");
        assert!(
            pets.contradiction_flags.is_empty(),
            "unrelated 80,000 vs 950/30/120 must not trigger false contradiction: {:?}",
            pets.contradiction_flags
        );

        // Explicit keyed parameter change (LOCK_TIMEOUT = 180s -> LOCK_TIMEOUT = 300s) MUST conflict
        let ds_old = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "DataStore Session Locking".to_string(),
                content: "DataManager UpdateAsync uses LOCK_TIMEOUT = 180s and AUTOSAVE_INTERVAL = 90s.".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("commit datastore old");

        let ds_new = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "DataStore Session Locking Update".to_string(),
                content: "DataManager UpdateAsync uses LOCK_TIMEOUT = 300s and AUTOSAVE_INTERVAL = 120s.".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("commit datastore new");
        assert!(
            !ds_new.contradiction_flags.is_empty(),
            "LOCK_TIMEOUT = 180s -> 300s should trigger parameter contradiction"
        );
        let revs = queries::load_node_revisions(&db, &ds_old.node.id).expect("load revisions");
        assert_eq!(revs.len(), 1);

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_2hop_clique_does_not_outrank_strong_fts_match() {
        let temp_dir = std::env::temp_dir().join(format!("cg-hop-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let db_path = temp_dir.join("hop.brain");
        let db = BrainDatabase::create_cartridge(&db_path, false).expect("create clean db");

        let hub = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "3D Craft & Standards".to_string(),
                content: "Z-fighting prevention and albedo caps across worlds.".to_string(),
                node_type: NodeType::Core,
                pinned: Some(true),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("hub");

        let ep1 = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Fix Cross-World Snap-Back Bug".to_string(),
                content: "Reset lastSafeGroundCF when teleporting between worlds and boss arenas.".to_string(),
                node_type: NodeType::Episodic,
                pinned: Some(false),
                link_to_id: Some(hub.node.id.clone()),
                relation: Some(EdgeRelation::RelatesTo),
                ..Default::default()            },
        )
        .expect("ep1");

        let ep2 = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Fix Boss Model Billboard Offset".to_string(),
                content: "Raised BillboardOffset above tall boss crowns in arenas.".to_string(),
                node_type: NodeType::Episodic,
                pinned: Some(false),
                link_to_id: Some(ep1.node.id.clone()),
                relation: Some(EdgeRelation::RelatesTo),
                ..Default::default()            },
        )
        .expect("ep2");

        // Episodic -> episodic must NOT infer `fixes`
        assert!(
            !ep2.linked_nodes
                .iter()
                .any(|l| l.id == ep1.node.id && l.relation == EdgeRelation::Fixes),
            "episodic bugfix should not infer `fixes` edge to another episodic bugfix"
        );

        let ep3 = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Fix UI Modal Lock".to_string(),
                content: "Only direct children register as modals over world banners.".to_string(),
                node_type: NodeType::Episodic,
                pinned: Some(false),
                link_to_id: Some(ep1.node.id.clone()),
                relation: Some(EdgeRelation::RelatesTo),
                ..Default::default()            },
        )
        .expect("ep3");
        queries::link_nodes(&db, &ep2.node.id, &hub.node.id, EdgeRelation::RelatesTo).expect("link");
        queries::link_nodes(&db, &ep3.node.id, &ep2.node.id, EdgeRelation::RelatesTo).expect("link");

        let target = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Endgame Rift Trials, WinterCitadel Co-Op & Fall-Recovery".to_string(),
                content: "WinterCitadel and RiftSanctuary run shared Co-Op boss encounters with HP scaling and Dash i-frames.".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("target");

        let recall = queries::hybrid_recall(
            &db,
            "Co-op boss HP scaling WinterCitadel RiftSanctuary Dash i-frames",
            4,
            0.1,
        )
        .expect("recall");
        assert_eq!(
            recall.hits.first().map(|h| h.node.id.as_str()),
            Some(target.node.id.as_str()),
            "strong direct FTS5/term match must rank #1 over episodic clique; got: {:?}",
            recall.hits.iter().map(|h| (&h.node.title, h.hop, h.score)).collect::<Vec<_>>()
        );

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_bilingual_ru_en_and_short_tag_recall() {
        let temp_dir = std::env::temp_dir().join(format!("cg-bi-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let db_path = temp_dir.join("bilingual.brain");
        let db = BrainDatabase::create_cartridge(&db_path, false).expect("create clean db");

        let monetization = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Monetization, Donation Shop & Receipt Deduplication".to_string(),
                content: "RobuxOnly server enforcement blocks shard buyout of GamePasses; ProcessReceipt deduplicates receipts #shop #security.".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("monetization");

        let snapback = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Fix Cross-World lastSafeGroundCF Snap-Back Bug".to_string(),
                content: "Fixed bug where teleporting between worlds snapped player back to previous island.".to_string(),
                node_type: NodeType::Episodic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("snapback");

        let ui_limit = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "UI Layout, Luau 200-Local Limit & QA Gate".to_string(),
                content: "Extract modules from UIController to stay under Luau 200 local variable register limit and fix modal frames.".to_string(),
                node_type: NodeType::Core,
                pinned: Some(true),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("ui_limit");

        let r1 = queries::hybrid_recall(
            &db,
            "монетизация донат магазин защита от накрутки чеков",
            3,
            0.1,
        )
        .expect("r1");
        assert!(
            r1.matched_node_ids.contains(&monetization.node.id),
            "RU monetization query should match EN monetization node; got {:?}",
            r1.hits.iter().map(|h| &h.node.title).collect::<Vec<_>>()
        );

        let r2 = queries::hybrid_recall(
            &db,
            "почему игрока телепортировало обратно на предыдущий остров при смене мира",
            3,
            0.1,
        )
        .expect("r2");
        assert!(
            r2.matched_node_ids.contains(&snapback.node.id),
            "RU teleport snap-back query should match EN bugfix node; got {:?}",
            r2.hits.iter().map(|h| &h.node.title).collect::<Vec<_>>()
        );

        let r3 = queries::hybrid_recall(
            &db,
            "ограничение количества локальных переменных в скрипте интерфейса и рамки модальных окон",
            3,
            0.1,
        )
        .expect("r3");
        assert!(
            r3.matched_node_ids.contains(&ui_limit.node.id),
            "RU UI local variable limit query should match EN UI node; got {:?}",
            r3.hits.iter().map(|h| &h.node.title).collect::<Vec<_>>()
        );

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_mcp_sleep_revisions_and_status_tools() {
        let db = BrainDatabase::open_in_memory().expect("in-memory db");
        let emitter = NoopPulseEmitter;

        let first = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "API Port Rule".to_string(),
                content: "Gateway port = 3000".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("first");

        let _ = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "memory_commit",
                    "arguments": {
                        "title": "API Port Update",
                        "content": "Gateway port = 8080",
                        "nodeType": "semantic"
                    }
                }
            }),
        )
        .expect("conflict commit");

        let rev_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "memory_revisions",
                    "arguments": { "nodeId": first.node.id }
                }
            }),
        )
        .expect("memory_revisions resp");
        let rev_json: Value = serde_json::from_str(
            rev_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .expect("parse revisions");
        assert!(rev_json["revisionCount"].as_u64().unwrap_or(0) >= 1);

        let status_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "memory_status",
                    "arguments": { "limit": 5 }
                }
            }),
        )
        .expect("memory_status resp");
        let status_json: Value = serde_json::from_str(
            status_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .expect("parse status");
        assert!(status_json["nodeCount"].as_u64().unwrap_or(0) >= 10);
        assert!(status_json["revisionCount"].as_u64().unwrap_or(0) >= 1);

        let sleep_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 13,
                "method": "tools/call",
                "params": {
                    "name": "memory_sleep",
                    "arguments": {}
                }
            }),
        )
        .expect("memory_sleep resp");
        let sleep_json: Value = serde_json::from_str(
            sleep_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .expect("parse sleep");
        assert!(sleep_json["report"]["durationMs"].as_u64().is_some());
    }

    #[test]
    fn test_real_ram_metric_and_zero_seed_counters() {
        let ram = queries::measure_process_ram_mb();
        assert!(ram > 0.5 && ram < 10_000.0, "expected realistic process RAM, got {ram}");

        let db = BrainDatabase::open_in_memory().expect("in-memory db");
        let snap = queries::load_graph_snapshot(&db).expect("load snapshot");
        assert_eq!(snap.tokens_saved, 0);
        assert_eq!(snap.recalls_count, 0);
        assert!(snap.ram_usage_mb > 0.5);
    }

    #[test]
    fn test_sleep_edge_decay_respects_last_fired_at_cooldown() {
        let temp_dir = std::env::temp_dir().join(format!("cg-sleep-cd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let brain_path = temp_dir.join("cooldown.brain");
        let db = BrainDatabase::create_cartridge(&brain_path, false).expect("create blank db");

        let n1 = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Fresh Alpha Node".to_string(),
                content: "Unique alpha subsystem details".to_string(),
                node_type: NodeType::Core,
                pinned: Some(true),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("n1");

        let n2 = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Fresh Beta Node".to_string(),
                content: "Distinct beta networking notes".to_string(),
                node_type: NodeType::Core,
                pinned: Some(true),
                link_to_id: Some(n1.node.id.clone()),
                relation: Some(EdgeRelation::DependsOn),
                ..Default::default()            },
        )
        .expect("n2");

        let n3 = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Stale Gamma Node".to_string(),
                content: "Old gamma storage calibration".to_string(),
                node_type: NodeType::Core,
                pinned: Some(true),
                link_to_id: Some(n1.node.id.clone()),
                relation: Some(EdgeRelation::RelatesTo),
                ..Default::default()            },
        )
        .expect("n3");

        // Make n3 -> n1 edge stale (older than 48h), keep n2 -> n1 fresh
        let old_ts = chrono::Utc::now().timestamp_millis() - 2 * 86_400_000;
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE edges SET last_fired_at = ?1, weight = 0.80 WHERE source_id = ?2 AND target_id = ?3",
                rusqlite::params![old_ts, n3.node.id, n1.node.id],
            )
            .map_err(|e| crate::db::DbError::QueryFailed(e.to_string()))?;
            Ok(())
        })
        .expect("age stale edge");

        let before_snap = queries::load_graph_snapshot(&db).expect("before snapshot");
        let fresh_weight_before = before_snap
            .edges
            .iter()
            .find(|e| e.source_id == n2.node.id && e.target_id == n1.node.id)
            .expect("fresh edge exists before sleep")
            .weight;

        let report = sleep::run_consolidation(&db).expect("run sleep");
        assert_eq!(report.decayed_edges, 1);

        let snap = queries::load_graph_snapshot(&db).expect("snapshot");
        let fresh_edge = snap
            .edges
            .iter()
            .find(|e| e.source_id == n2.node.id && e.target_id == n1.node.id)
            .expect("fresh edge exists");
        assert!((fresh_edge.weight - fresh_weight_before).abs() < 1e-6);

        let stale_edge = snap
            .edges
            .iter()
            .find(|e| e.source_id == n3.node.id && e.target_id == n1.node.id)
            .expect("stale edge exists");
        assert!(stale_edge.weight < 0.80);

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_mcp_memory_update_and_delete() {
        let temp_dir = std::env::temp_dir().join(format!("cg-upd-del-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let brain_path = temp_dir.join("crud.brain");
        let db = BrainDatabase::create_cartridge(&brain_path, false).expect("create blank db");
        let emitter = NoopPulseEmitter;

        let a = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Cache Strategy".to_string(),
                content: "Initial TTL = 60s".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("commit a");

        let b = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Worker Pool".to_string(),
                content: "Pool size = 4".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: Some(a.node.id.clone()),
                relation: Some(EdgeRelation::DependsOn),
                ..Default::default()            },
        )
        .expect("commit b");

        // 1. memory_update records previous version in node_revisions
        let upd_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 100,
                "method": "tools/call",
                "params": {
                    "name": "memory_update",
                    "arguments": {
                        "nodeId": a.node.id,
                        "title": "Cache Strategy v2",
                        "content": "Updated TTL = 300s",
                        "nodeType": "core",
                        "pinned": true,
                        "reason": "Tuned cache TTL after load test"
                    }
                }
            }),
        )
        .expect("memory_update response");
        let upd_json: Value = serde_json::from_str(
            upd_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .expect("parse memory_update");
        assert_eq!(upd_json["updated"], true);
        assert_eq!(upd_json["revisionRecorded"], true);
        assert_eq!(upd_json["node"]["title"], "Cache Strategy v2");
        assert_eq!(upd_json["node"]["nodeType"], "core");
        assert_eq!(upd_json["node"]["pinned"], true);

        let revs = queries::load_node_revisions(&db, &a.node.id).expect("load revisions");
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0].previous_title, "Cache Strategy");
        assert_eq!(revs[0].previous_content, "Initial TTL = 60s");
        assert_eq!(revs[0].reason, "Tuned cache TTL after load test");

        // 2. memory_delete removes edge by sourceId/targetId
        let del_edge_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 101,
                "method": "tools/call",
                "params": {
                    "name": "memory_delete",
                    "arguments": {
                        "sourceId": b.node.id,
                        "targetId": a.node.id,
                        "relation": "depends_on"
                    }
                }
            }),
        )
        .expect("delete edge resp");
        let del_edge_json: Value = serde_json::from_str(
            del_edge_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .expect("parse delete edge");
        assert_eq!(del_edge_json["kind"], "edge");
        assert_eq!(del_edge_json["deleted"], true);

        // 3. memory_delete removes node by nodeId
        let del_node_resp = handle_jsonrpc_value(
            &db,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 102,
                "method": "tools/call",
                "params": {
                    "name": "memory_delete",
                    "arguments": { "nodeId": b.node.id }
                }
            }),
        )
        .expect("delete node resp");
        let del_node_json: Value = serde_json::from_str(
            del_node_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .expect("parse delete node");
        assert_eq!(del_node_json["kind"], "node");
        assert_eq!(del_node_json["deleted"], true);
        assert!(queries::load_node_by_id(&db, &b.node.id).expect("check deleted").is_none());

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_mcp_memory_cartridge_list_create_and_switch() {
        let temp_dir = std::env::temp_dir().join(format!("cg-mcp-cart-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let default_path = temp_dir.join("default.brain");
        let default_db = BrainDatabase::open(&default_path).expect("open default");
        let ctx = McpServerContext {
            db: Arc::new(RwLock::new(default_db)),
            app_data_dir: temp_dir.clone(),
            default_brain_path: default_path.clone(),
        };
        let emitter = NoopPulseEmitter;

        // 1. Create a new clean cartridge via MCP
        let create_resp = handle_jsonrpc_with_context(
            &ctx,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 200,
                "method": "tools/call",
                "params": {
                    "name": "memory_cartridge",
                    "arguments": {
                        "action": "create",
                        "name": "alpha-project",
                        "seedStarter": false
                    }
                }
            }),
        )
        .expect("create cartridge resp");
        let create_json: Value = serde_json::from_str(
            create_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .expect("parse create cartridge");
        assert_eq!(create_json["action"], "create");
        assert_eq!(create_json["activeName"], "alpha-project.brain");

        // Commit a node into the newly switched active cartridge
        let _ = handle_jsonrpc_with_context(
            &ctx,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 201,
                "method": "tools/call",
                "params": {
                    "name": "memory_commit",
                    "arguments": {
                        "title": "Alpha Isolation",
                        "content": "Lives exclusively in alpha-project.brain"
                    }
                }
            }),
        )
        .expect("commit to alpha");

        // 2. List cartridges
        let list_resp = handle_jsonrpc_with_context(
            &ctx,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 202,
                "method": "tools/call",
                "params": {
                    "name": "memory_cartridge",
                    "arguments": { "action": "list" }
                }
            }),
        )
        .expect("list resp");
        let list_json: Value = serde_json::from_str(
            list_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .expect("parse list");
        assert_eq!(list_json["activeName"], "alpha-project.brain");
        assert!(list_json["cartridges"].as_array().map(Vec::len).unwrap_or(0) >= 2);

        // 3. Switch back to default.brain
        let switch_resp = handle_jsonrpc_with_context(
            &ctx,
            &emitter,
            json!({
                "jsonrpc": "2.0",
                "id": 203,
                "method": "tools/call",
                "params": {
                    "name": "memory_cartridge",
                    "arguments": {
                        "action": "switch",
                        "name": "default.brain"
                    }
                }
            }),
        )
        .expect("switch resp");
        let switch_json: Value = serde_json::from_str(
            switch_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .expect("parse switch");
        assert_eq!(switch_json["activeName"], "default.brain");

        // Verify alpha-project node is isolated from default.brain
        let default_snap = queries::load_graph_snapshot(&ctx.current_db().unwrap()).unwrap();
        assert!(!default_snap.nodes.iter().any(|n| n.title == "Alpha Isolation"));

        drop(ctx);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_obsidian_one_way_markdown_import() {
        let temp_dir = std::env::temp_dir().join(format!("cg-obs-{}", uuid::Uuid::new_v4()));
        let vault_dir = temp_dir.join("vault");
        let sub_dir = vault_dir.join("architecture");
        let hidden_dir = vault_dir.join(".obsidian");
        std::fs::create_dir_all(&sub_dir).expect("create vault sub");
        std::fs::create_dir_all(&hidden_dir).expect("create .obsidian");

        std::fs::write(
            hidden_dir.join("ignored.md"),
            "# Should Be Ignored\nInternal Obsidian config.",
        )
        .expect("write hidden");

        std::fs::write(
            vault_dir.join("Database Choice.md"),
            "---\ntags: [sqlite, storage]\npinned: true\n---\n# Database Choice\n\nWe store local state in SQLite and link to [[Sync Protocol|Sync]] and [[architecture/Caching Layer#L1]].\n\n#localfirst\n",
        )
        .expect("write note 1");

        std::fs::write(
            vault_dir.join("Sync Protocol.md"),
            "# Sync Protocol\n\nUses WAL polling and relies on [[Database Choice]].\n",
        )
        .expect("write note 2");

        std::fs::write(
            sub_dir.join("Caching Layer.md"),
            "---\ntype: semantic\n---\nIn-memory LRU cache supporting [[Database Choice]].\n",
        )
        .expect("write note 3");

        let brain_path = temp_dir.join("imported.brain");
        let db = BrainDatabase::create_cartridge(&brain_path, false).expect("create blank db");

        let report = importer::import_obsidian_vault(&db, &vault_dir).expect("import vault");
        assert_eq!(report.total_files, 3);
        assert_eq!(report.imported_nodes, 3);
        assert_eq!(report.skipped_nodes, 0);
        assert_eq!(report.created_links, 4);

        let snap = queries::load_graph_snapshot(&db).expect("load snapshot");
        assert_eq!(snap.nodes.len(), 3);
        let db_node = snap
            .nodes
            .iter()
            .find(|n| n.title == "Database Choice")
            .expect("db choice node");
        assert!(db_node.pinned);
        assert_eq!(db_node.node_type, NodeType::Core);
        assert!(db_node.content.contains("#sqlite"));
        assert!(db_node.content.contains("#localfirst"));

        // Re-running import skips existing notes cleanly without creating duplicates
        let second = importer::import_obsidian_vault(&db, &vault_dir).expect("re-import vault");
        assert_eq!(second.imported_nodes, 0);
        assert_eq!(second.skipped_nodes, 3);

        drop(db);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_link_nodes_deduplicates_bidirectional_edges() {
        let db = BrainDatabase::open_in_memory().expect("in-memory db");
        let a = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Alpha Module".to_string(),
                content: "First independent test node alpha_xyz".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: None,
                relation: None,
                ..Default::default()            },
        )
        .expect("commit alpha");
        let b = queries::commit_node(
            &db,
            CommitNodeInput {
                title: "Beta Module".to_string(),
                content: "Second independent test node beta_uvw".to_string(),
                node_type: NodeType::Semantic,
                pinned: Some(false),
                link_to_id: Some(a.node.id.clone()),
                relation: Some(EdgeRelation::RelatesTo),
                ..Default::default()            },
        )
        .expect("commit beta");

        let edges_before: Vec<MemoryEdgeRecord> = queries::load_graph_snapshot(&db)
            .expect("snap before")
            .edges
            .into_iter()
            .filter(|e| {
                (e.source_id == a.node.id && e.target_id == b.node.id)
                    || (e.source_id == b.node.id && e.target_id == a.node.id)
            })
            .collect();
        assert_eq!(edges_before.len(), 1);
        assert!((edges_before[0].weight - 0.80).abs() < 1e-6);

        // Linking in opposite direction with lower default weight (0.65) must NOT create a duplicate
        // and must preserve the maximum weight (0.80) while incrementing fire_count.
        let updated = queries::link_nodes(&db, &a.node.id, &b.node.id, EdgeRelation::RelatesTo)
            .expect("reverse link");
        assert!((updated.weight - 0.80).abs() < 1e-6);
        assert_eq!(updated.fire_count, 2);

        let edges_after: Vec<MemoryEdgeRecord> = queries::load_graph_snapshot(&db)
            .expect("snap after")
            .edges
            .into_iter()
            .filter(|e| {
                (e.source_id == a.node.id && e.target_id == b.node.id)
                    || (e.source_id == b.node.id && e.target_id == a.node.id)
            })
            .collect();
        assert_eq!(edges_after.len(), 1);
    }

    #[test]
    fn test_ui_preferences_onboarding_persistence() {
        let temp_dir = std::env::temp_dir().join(format!("cg-uipref-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");

        let initial = load_ui_preferences(&temp_dir);
        assert!(!initial.onboarding_completed);

        let updated = UiPreferences {
            onboarding_completed: true,
        };
        save_ui_preferences(&temp_dir, &updated).expect("save ui prefs");

        let reloaded = load_ui_preferences(&temp_dir);
        assert!(reloaded.onboarding_completed);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
