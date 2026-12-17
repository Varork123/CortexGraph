use std::fs;

use cortexgraph_lib::brain::{scanner, sleep};
use cortexgraph_lib::db::queries::{
    self, bulk_delete_nodes, bulk_update_nodes, check_stale_files, commit_node,
    compute_brain_health, hybrid_recall_with_options, verify_node_file_freshness, CommitNodeInput,
    NodeType,
};
use cortexgraph_lib::db::snapshots::{
    create_snapshot_in_dir, default_snapshots_dir_for_brain, list_snapshots_in_dir,
    restore_snapshot_from_path,
};
use cortexgraph_lib::db::templates::{
    apply_cartridge_template, list_cartridge_templates, CartridgeTemplateId,
};
use cortexgraph_lib::db::BrainDatabase;
use cortexgraph_lib::mcp::server::{handle_jsonrpc_value, NoopPulseEmitter};
use rusqlite::Connection;
use serde_json::{json, Value};

#[test]
fn test_project_scanner_ignores_noise_and_creates_idempotent_passport() {
    let temp_dir = std::env::temp_dir().join(format!("cg-scan-{}", uuid::Uuid::new_v4()));
    let proj_dir = temp_dir.join("my-awesome-app");
    fs::create_dir_all(proj_dir.join("src-tauri/src")).expect("create rust src");
    fs::create_dir_all(proj_dir.join("src/lib/components")).expect("create svelte src");
    fs::create_dir_all(proj_dir.join("src/ServerScriptService")).expect("create luau src");
    fs::create_dir_all(proj_dir.join("node_modules/left-pad")).expect("create node_modules");
    fs::create_dir_all(proj_dir.join("target/debug")).expect("create target");
    fs::create_dir_all(proj_dir.join(".git")).expect("create .git");

    fs::write(
        proj_dir.join("src-tauri/Cargo.toml"),
        "[package]\nname = \"my-awesome-app\"\nedition = \"2021\"\n[dependencies]\ntauri = \"2\"\nrusqlite = \"0.38\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(
        proj_dir.join("package.json"),
        r#"{"name":"my-awesome-app","dependencies":{"svelte":"^5.0.0","vite":"^8.0.0"}}"#,
    )
    .expect("write package.json");
    fs::write(
        proj_dir.join("default.project.json"),
        r#"{"name":"my-awesome-app"}"#,
    )
    .expect("write default.project.json");
    fs::write(proj_dir.join("src-tauri/src/main.rs"), "fn main() {}\n").expect("write main.rs");
    fs::write(
        proj_dir.join("src/lib/components/App.svelte"),
        "<script>let count = 0;</script>",
    )
    .expect("write App.svelte");
    fs::write(
        proj_dir.join("src/ServerScriptService/Init.server.luau"),
        "--!strict\nprint('ready')",
    )
    .expect("write luau");

    // Noisy files that MUST be skipped
    fs::write(
        proj_dir.join("node_modules/left-pad/index.js"),
        "module.exports = {};",
    )
    .expect("write noise 1");
    fs::write(
        proj_dir.join("target/debug/generated.rs"),
        "fn generated() {}",
    )
    .expect("write noise 2");
    fs::write(proj_dir.join(".git/HEAD"), "ref: refs/heads/main\n").expect("write noise 3");

    let brain_path = temp_dir.join("scan.brain");
    let db = BrainDatabase::create_cartridge(&brain_path, false).expect("create blank brain");

    let report = scanner::scan_project_structure(&db, &proj_dir, true).expect("scan project");
    assert_eq!(report.project_name, "my-awesome-app");
    assert!(report.ignored_dirs_skipped >= 3);
    assert_eq!(report.total_files_scanned, 6);
    assert!(report.languages.iter().any(|l| l.language == "Rust"));
    assert!(report.languages.iter().any(|l| l.language == "Svelte"));
    assert!(report.languages.iter().any(|l| l.language == "Luau"));
    assert!(report.frameworks.iter().any(|f| f.contains("Tauri")));
    assert!(!report.committed_node_ids.is_empty());

    let snap = queries::load_graph_snapshot(&db).expect("load snap");
    let passport = snap
        .nodes
        .iter()
        .find(|n| n.title.starts_with("Паспорт проекта:"))
        .expect("passport node created");
    assert_eq!(passport.node_type, NodeType::Core);
    assert!(passport.pinned);
    assert_eq!(passport.source_kind, "scan");
    assert!(passport.file_path.is_some());
    assert!(passport.file_hash.is_some());

    // Re-scan updates in-place instead of duplicating passport/zones
    let second = scanner::scan_project_structure(&db, &proj_dir, true).expect("rescan project");
    assert_eq!(second.committed_node_ids.len(), 0);
    assert!(!second.updated_node_ids.is_empty());

    drop(db);
    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_file_grounding_staleness_and_legacy_migration() {
    let temp_dir = std::env::temp_dir().join(format!("cg-stale-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).expect("create temp dir");
    let legacy_path = temp_dir.join("legacy.brain");

    // Create a legacy v0.1 SQLite DB without file_path/file_hash/source_kind/confidence/tags
    {
        let conn = Connection::open(&legacy_path).expect("open raw legacy sqlite");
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
            INSERT INTO nodes (id, title, content, node_type, pinned, strength, retention, access_count, token_estimate, created_at, last_accessed_at, updated_at)
            VALUES ('legacy-1', 'Legacy Rule', 'Stored before v0.4 schema', 'core', 1, 10.0, 1.0, 3, 20, 1000, 1000, 1000);
            "#,
        )
        .expect("seed legacy schema");
    }

    let db = BrainDatabase::open_cartridge(&legacy_path).expect("open and migrate legacy brain");
    let migrated_snap = queries::load_graph_snapshot(&db).expect("load migrated snap");
    assert_eq!(migrated_snap.nodes.len(), 1);
    assert_eq!(migrated_snap.nodes[0].source_kind, "manual");
    assert!((migrated_snap.nodes[0].confidence - 1.0).abs() < 1e-6);

    // Create a bound source file on disk
    let proj_dir = temp_dir.join("proj");
    fs::create_dir_all(&proj_dir).expect("create proj dir");
    let watched_file = proj_dir.join("auth.rs");
    fs::write(&watched_file, "pub fn verify_jwt() -> bool { true }\n").expect("write auth.rs");
    let initial_hash = queries::compute_file_hash(&watched_file).expect("compute initial hash");

    let grounded = commit_node(
        &db,
        CommitNodeInput {
            title: "JWT Auth Rule".to_string(),
            content: "JWT verification in auth.rs #auth #security".to_string(),
            node_type: NodeType::Semantic,
            pinned: Some(true),
            file_path: Some("auth.rs".to_string()),
            file_hash: Some(initial_hash),
            source_kind: Some("manual".to_string()),
            tags: Some("auth,jwt".to_string()),
            ..Default::default()
        },
    )
    .expect("commit grounded node");

    // Fresh before file edit
    let stale_before = check_stale_files(&db, Some(&proj_dir)).expect("check stale before");
    assert!(stale_before.is_empty());

    // Modify file on disk -> stale
    fs::write(
        &watched_file,
        "pub fn verify_jwt(strict: bool) -> bool { strict }\n",
    )
    .expect("modify auth.rs");

    let stale_after = check_stale_files(&db, Some(&proj_dir)).expect("check stale after");
    assert_eq!(stale_after.len(), 1);
    assert_eq!(stale_after[0].node_id, grounded.node.id);
    assert_eq!(stale_after[0].status, "stale");

    // Hybrid recall flags potentially stale hit
    let recall = hybrid_recall_with_options(
        &db,
        "verify_jwt",
        4,
        0.05,
        Some(&["auth".to_string()]),
        Some(&proj_dir),
    )
    .expect("recall with focus and project root");
    let hit = recall
        .hits
        .iter()
        .find(|h| h.node.id == grounded.node.id)
        .expect("grounded node in recall");
    assert_eq!(hit.stale_status.as_deref(), Some("stale"));

    // Verify refreshes hash -> fresh again
    verify_node_file_freshness(&db, &grounded.node.id, Some(&proj_dir)).expect("verify freshness");
    let stale_verified = check_stale_files(&db, Some(&proj_dir)).expect("check after verify");
    assert!(stale_verified.is_empty());

    // Remove file -> missing
    fs::remove_file(&watched_file).expect("remove auth.rs");
    let stale_missing = check_stale_files(&db, Some(&proj_dir)).expect("check missing");
    assert_eq!(stale_missing.len(), 1);
    assert_eq!(stale_missing[0].status, "missing");

    drop(db);
    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_snapshots_auto_sleep_and_rollback() {
    let temp_dir = std::env::temp_dir().join(format!("cg-snap-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).expect("create temp dir");
    let brain_path = temp_dir.join("active.brain");

    let db = BrainDatabase::create_cartridge(&brain_path, false).expect("create blank brain");
    let ep = commit_node(
        &db,
        CommitNodeInput {
            title: "Temporary Session Note".to_string(),
            content: "Детали отладки временного воркера".to_string(),
            node_type: NodeType::Episodic,
            pinned: Some(false),
            ..Default::default()
        },
    )
    .expect("commit episodic");
    let core = commit_node(
        &db,
        CommitNodeInput {
            title: "Core Invariant".to_string(),
            content: "SQLite WAL always enabled".to_string(),
            node_type: NodeType::Core,
            pinned: Some(true),
            ..Default::default()
        },
    )
    .expect("commit core");

    let snap_dir = default_snapshots_dir_for_brain(&brain_path).expect("snapshots dir");
    let manual_snap = create_snapshot_in_dir(&db, &snap_dir, "manual").expect("manual snapshot");
    assert_eq!(manual_snap.node_count, 2);

    // Decay episodic node and run sleep -> auto-snapshot created + node archived
    queries::simulate_forgetting(&db, 45.0).expect("simulate forgetting");
    let sleep_report = sleep::run_consolidation(&db).expect("run sleep");
    assert!(sleep_report.snapshot_id.is_some());
    assert_eq!(sleep_report.archived_nodes, 1);

    let after_sleep = queries::load_graph_snapshot(&db).expect("snap after sleep");
    let ep_after_sleep = after_sleep
        .nodes
        .iter()
        .find(|n| n.id == ep.node.id)
        .expect("episodic still exists in archive");
    assert_eq!(ep_after_sleep.node_type, NodeType::Archive);

    // Delete core node accidentally
    queries::delete_node(&db, &core.node.id).expect("delete core node");
    assert_eq!(
        queries::load_graph_snapshot(&db).expect("snap").nodes.len(),
        1
    );

    // Restore from auto-sleep snapshot (taken right before sleep!)
    let sleep_snap_path = sleep_report.snapshot_path.expect("sleep snapshot path");
    restore_snapshot_from_path(&db, std::path::Path::new(&sleep_snap_path), Some(&snap_dir))
        .expect("restore snapshot");

    let restored = queries::load_graph_snapshot(&db).expect("load restored snap");
    assert_eq!(restored.nodes.len(), 2);
    let restored_ep = restored
        .nodes
        .iter()
        .find(|n| n.id == ep.node.id)
        .expect("restored episodic");
    assert_eq!(restored_ep.node_type, NodeType::Episodic);

    let all_snaps = list_snapshots_in_dir(&snap_dir, "active.brain");
    assert!(all_snaps.iter().any(|s| s.reason == "pre-restore"));
    assert!(all_snaps.iter().any(|s| s.reason == "auto-sleep"));
    assert!(all_snaps.iter().any(|s| s.reason == "manual"));

    drop(db);
    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_cartridge_templates_and_bulk_operations() {
    let catalog = list_cartridge_templates();
    assert_eq!(catalog.len(), 6);

    for (tpl_id, min_nodes) in [
        (CartridgeTemplateId::RobloxGamedev, 6),
        (CartridgeTemplateId::WebSaas, 5),
        (CartridgeTemplateId::AiAutomation, 5),
        (CartridgeTemplateId::PersonalKnowledge, 5),
    ] {
        let temp_dir = std::env::temp_dir().join(format!("cg-tpl-{}", uuid::Uuid::new_v4()));
        let brain_path = temp_dir.join("tpl.brain");
        let db = BrainDatabase::create_cartridge(&brain_path, false).expect("create blank");
        let count = apply_cartridge_template(&db, tpl_id).expect("apply template");
        assert!(count >= min_nodes);

        let snap = queries::load_graph_snapshot(&db).expect("load template snap");
        assert_eq!(snap.nodes.len(), count);
        assert!(!snap.edges.is_empty());

        if tpl_id == CartridgeTemplateId::WebSaas {
            let ids: Vec<String> = snap.nodes.iter().take(2).map(|n| n.id.clone()).collect();
            let updated = bulk_update_nodes(&db, &ids, Some(NodeType::Semantic), Some(false))
                .expect("bulk update");
            assert_eq!(updated.len(), 2);
            assert!(updated
                .iter()
                .all(|n| !n.pinned && n.node_type == NodeType::Semantic));

            let deleted = bulk_delete_nodes(&db, &ids[..1]).expect("bulk delete");
            assert_eq!(deleted, 1);
            let after_del = queries::load_graph_snapshot(&db).expect("after bulk delete");
            assert_eq!(after_del.nodes.len(), count - 1);
        }

        drop(db);
        let _ = fs::remove_dir_all(&temp_dir);
    }
}

#[test]
fn test_mcp_project_scan_overview_and_health() {
    let temp_dir = std::env::temp_dir().join(format!("cg-mcp-v4-{}", uuid::Uuid::new_v4()));
    let proj_dir = temp_dir.join("demo-repo");
    fs::create_dir_all(proj_dir.join("src")).expect("create src");
    fs::write(
        proj_dir.join("Cargo.toml"),
        "[package]\nname = \"demo-repo\"\nedition = \"2021\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(proj_dir.join("src/main.rs"), "fn main() {}\n").expect("write main.rs");

    let brain_path = temp_dir.join("mcp.brain");
    let db = BrainDatabase::create_cartridge(&brain_path, false).expect("create blank brain");
    let emitter = NoopPulseEmitter;

    let scan_resp = handle_jsonrpc_value(
        &db,
        &emitter,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "memory_project_scan",
                "arguments": {
                    "projectPath": proj_dir.display().to_string(),
                    "commitToBrain": true
                }
            }
        }),
    )
    .expect("mcp scan response");
    let scan_json: Value = serde_json::from_str(
        scan_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("scan text"),
    )
    .expect("parse scan json");
    assert_eq!(scan_json["projectName"], "demo-repo");

    let overview_resp = handle_jsonrpc_value(
        &db,
        &emitter,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "memory_project_overview",
                "arguments": {
                    "focus": "rust",
                    "maxTokens": 600
                }
            }
        }),
    )
    .expect("mcp overview response");
    let overview_json: Value = serde_json::from_str(
        overview_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("overview text"),
    )
    .expect("parse overview json");
    assert!(overview_json["overviewTokenEstimate"].as_u64().unwrap_or(9999) <= 600);
    assert!(overview_json["keyContext"]
        .as_array()
        .is_some_and(|arr| !arr.is_empty()));

    let health = compute_brain_health(&db, Some(&proj_dir), 0).expect("compute health");
    assert!(health.grounded_nodes >= 1);
    assert_eq!(health.stale_files_count, 0);

    drop(db);
    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_auto_sleep_snapshots_deduplicate_and_respect_limit() {
    let temp_dir = std::env::temp_dir().join(format!("cg-snap-limit-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).expect("create temp dir");
    let brain_path = temp_dir.join("active.brain");

    let db = BrainDatabase::create_cartridge(&brain_path, false).expect("create blank brain");
    commit_node(
        &db,
        CommitNodeInput {
            title: "Core Rule".to_string(),
            content: "Always keep snapshots tidy".to_string(),
            node_type: NodeType::Core,
            pinned: Some(true),
            ..Default::default()
        },
    )
    .expect("commit core");

    let snap_dir = default_snapshots_dir_for_brain(&brain_path).expect("snapshots dir");
    let manual = create_snapshot_in_dir(&db, &snap_dir, "manual").expect("manual snap");

    // Repeated sleep calls with identical state / within cooldown must NOT spam snapshots
    let first_sleep = sleep::run_consolidation(&db).expect("sleep 1");
    let second_sleep = sleep::run_consolidation(&db).expect("sleep 2");
    let third_sleep = sleep::run_consolidation(&db).expect("sleep 3");

    assert_eq!(first_sleep.snapshot_id, second_sleep.snapshot_id);
    assert_eq!(first_sleep.snapshot_id, third_sleep.snapshot_id);

    // Even if content changes during cooldown, only 1 auto-sleep snapshot exists in the window
    commit_node(
        &db,
        CommitNodeInput {
            title: "Extra Semantic".to_string(),
            content: "Second node added within cooldown".to_string(),
            node_type: NodeType::Semantic,
            pinned: Some(false),
            ..Default::default()
        },
    )
    .expect("commit semantic");
    let fourth_sleep = sleep::run_consolidation(&db).expect("sleep 4");
    assert_eq!(fourth_sleep.snapshot_id, first_sleep.snapshot_id);

    let listed = list_snapshots_in_dir(&snap_dir, "active.brain");
    let auto_count = listed.iter().filter(|s| s.reason == "auto-sleep").count();
    assert_eq!(auto_count, 1);

    // Simulate 7 historical auto-sleep files -> pruning keeps at most 5 auto-sleep and preserves manual
    for i in 1..=7_i64 {
        let legacy_path = snap_dir.join(format!("{}__auto-sleep__h00000000000{}.brain", 1_700_000_000_000_i64 + i * 100_000, i));
        fs::copy(&manual.path, &legacy_path).expect("copy legacy auto-sleep");
    }
    let _ = create_snapshot_in_dir(&db, &snap_dir, "manual").expect("manual trigger prune");
    let after_prune = list_snapshots_in_dir(&snap_dir, "active.brain");
    let auto_after = after_prune.iter().filter(|s| s.reason == "auto-sleep").count();
    let manual_after = after_prune.iter().filter(|s| s.reason == "manual").count();
    assert_eq!(auto_after, 5);
    assert_eq!(manual_after, 2);

    drop(db);
    let _ = fs::remove_dir_all(&temp_dir);
}
