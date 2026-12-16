use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::db::queries::{
    find_recent_nodes_since, load_graph_snapshot, read_sync_fingerprint, ContradictionFlag,
    LinkedNodeSummary, MemoryNodeRecord,
};
use crate::db::BrainDatabase;
use crate::mcp::server::{PulseEmitter, SynapsePulseEvent};

#[cfg(windows)]
pub const DEFAULT_IPC_ENDPOINT: &str = r"\\.\pipe\cortexgraph-ipc";
#[cfg(not(windows))]
pub const DEFAULT_IPC_ENDPOINT: &str = "/tmp/cortexgraph-ipc.sock";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IpcEventMessage {
    SynapsePulse {
        payload: SynapsePulseEvent,
    },
    NodeCommitted {
        node: MemoryNodeRecord,
        #[serde(default)]
        linked_nodes: Vec<LinkedNodeSummary>,
        potential_contradictions: Vec<String>,
        #[serde(default)]
        contradiction_flags: Vec<ContradictionFlag>,
        #[serde(default)]
        source: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeCommittedPayload {
    pub node: MemoryNodeRecord,
    #[serde(default)]
    pub linked_nodes: Vec<LinkedNodeSummary>,
    pub potential_contradictions: Vec<String>,
    #[serde(default)]
    pub contradiction_flags: Vec<ContradictionFlag>,
    #[serde(default)]
    pub source: String,
}

/// Emitter used by `--mcp-stdio` child processes to push real-time events
/// to the open CortexGraph GUI window over Named Pipe / Unix Socket.
#[derive(Debug, Clone)]
pub struct IpcPulseEmitter {
    endpoint: String,
}

impl Default for IpcPulseEmitter {
    fn default() -> Self {
        Self {
            endpoint: DEFAULT_IPC_ENDPOINT.to_string(),
        }
    }
}

impl IpcPulseEmitter {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
        }
    }

    pub fn send_message(&self, msg: &IpcEventMessage) -> std::io::Result<()> {
        let mut line = serde_json::to_string(msg)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        line.push('\n');

        #[cfg(windows)]
        {
            use std::fs::OpenOptions;
            use std::io::Write;
            let mut pipe = OpenOptions::new().write(true).open(&self.endpoint)?;
            pipe.write_all(line.as_bytes())?;
            pipe.flush()?;
            Ok(())
        }

        #[cfg(not(windows))]
        {
            use std::io::Write;
            use std::os::unix::net::UnixStream;
            let mut stream = UnixStream::connect(&self.endpoint)?;
            stream.write_all(line.as_bytes())?;
            stream.flush()?;
            Ok(())
        }
    }
}

impl PulseEmitter for IpcPulseEmitter {
    fn emit_synapse_pulse(&self, payload: &SynapsePulseEvent) {
        let _ = self.send_message(&IpcEventMessage::SynapsePulse {
            payload: payload.clone(),
        });
    }

    fn emit_node_committed(
        &self,
        node: &MemoryNodeRecord,
        linked_nodes: &[LinkedNodeSummary],
        potential_contradictions: &[String],
        contradiction_flags: &[ContradictionFlag],
        source: &str,
    ) {
        let _ = self.send_message(&IpcEventMessage::NodeCommitted {
            node: node.clone(),
            linked_nodes: linked_nodes.to_vec(),
            potential_contradictions: potential_contradictions.to_vec(),
            contradiction_flags: contradiction_flags.to_vec(),
            source: source.to_string(),
        });
    }
}

/// Spawns the Named Pipe / Unix Socket IPC listener in the GUI process so external
/// `--mcp-stdio` invocations immediately animate pulses and new nodes in the canvas.
pub fn spawn_ipc_listener(
    app: AppHandle,
    db_state: Arc<RwLock<BrainDatabase>>,
    last_pipe_event_ms: Arc<AtomicI64>,
) {
    std::thread::Builder::new()
        .name("cortexgraph-ipc-server".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    eprintln!("failed to start IPC listener runtime: {err}");
                    return;
                }
            };

            rt.block_on(async move {
                let _ = run_ipc_server_loop(DEFAULT_IPC_ENDPOINT, move |msg| {
                    last_pipe_event_ms.store(Utc::now().timestamp_millis(), Ordering::Relaxed);
                    dispatch_ipc_to_ui(&app, &db_state, msg);
                })
                .await;
            });
        })
        .ok();
}

/// Spawns a lightweight 250 ms SQLite WAL/data_version fallback monitor so any
/// external `.brain` modification (even if Named Pipe was unavailable) syncs the GUI.
pub fn spawn_wal_monitor(
    app: AppHandle,
    db_state: Arc<RwLock<BrainDatabase>>,
    last_pipe_event_ms: Arc<AtomicI64>,
) {
    std::thread::Builder::new()
        .name("cortexgraph-wal-monitor".to_string())
        .spawn(move || {
            let mut prev_state = db_state.read().ok().and_then(|db| {
                read_sync_fingerprint(&db)
                    .ok()
                    .map(|fp| (db.path().to_path_buf(), fp))
            });

            loop {
                std::thread::sleep(Duration::from_millis(250));

                let db = match db_state.read() {
                    Ok(guard) => guard.clone(),
                    Err(_) => continue,
                };

                let curr_path = db.path().to_path_buf();
                let Ok(curr_fp) = read_sync_fingerprint(&db) else {
                    continue;
                };

                let Some((ref prev_path, ref prev_val)) = prev_state else {
                    prev_state = Some((curr_path, curr_fp));
                    continue;
                };

                // Cartridge switched in GUI: reset baseline without emitting external wal-sync
                if *prev_path != curr_path {
                    prev_state = Some((curr_path, curr_fp));
                    continue;
                }

                // `PRAGMA data_version` only advances when a DIFFERENT SQLite connection writes.
                // GUI commands (Recall, commit, reinforce, sleep) share this connection, so
                // updating `prev_state` here prevents overwriting active UI Recall highlights.
                if curr_fp.data_version == prev_val.data_version {
                    if curr_fp != *prev_val {
                        prev_state = Some((curr_path, curr_fp));
                    }
                    continue;
                }

                let prev_fp = prev_val.clone();
                prev_state = Some((curr_path, curr_fp));
                let now_ms = Utc::now().timestamp_millis();
                let pipe_recent =
                    now_ms.saturating_sub(last_pipe_event_ms.load(Ordering::Relaxed)) <= 400;

                if !pipe_recent {
                    if let Ok((recent_nodes, contradictions)) =
                        find_recent_nodes_since(&db, prev_fp.max_updated_at, prev_fp.max_accessed_at)
                    {
                        let ids: Vec<String> =
                            recent_nodes.iter().map(|n| n.id.clone()).collect();
                        if !ids.is_empty() {
                            let _ = app.emit(
                                "synapse_pulse",
                                &SynapsePulseEvent {
                                    query: "wal-sync".to_string(),
                                    matched_node_ids: ids,
                                    activated_edge_keys: Vec::new(),
                                    estimated_tokens_saved: 0,
                                    hits: Vec::new(),
                                    source: "mcp".to_string(),
                                },
                            );
                        }
                        if !contradictions.is_empty() {
                            let _ = app.emit("brain://contradiction-detected", &contradictions);
                        }
                    }
                }

                if let Ok(snapshot) = load_graph_snapshot(&db) {
                    let _ = app.emit("brain://graph-synced", &snapshot);
                }
            }
        })
        .ok();
}

fn dispatch_ipc_to_ui(
    app: &AppHandle,
    db_state: &Arc<RwLock<BrainDatabase>>,
    msg: IpcEventMessage,
) {
    match msg {
        IpcEventMessage::SynapsePulse { payload } => {
            let _ = app.emit("synapse_pulse", &payload);
        }
        IpcEventMessage::NodeCommitted {
            node,
            linked_nodes,
            potential_contradictions,
            contradiction_flags,
            source,
        } => {
            let _ = app.emit(
                "brain://node-committed",
                &NodeCommittedPayload {
                    node,
                    linked_nodes,
                    potential_contradictions: potential_contradictions.clone(),
                    contradiction_flags,
                    source,
                },
            );
            if !potential_contradictions.is_empty() {
                let _ = app.emit("brain://contradiction-detected", &potential_contradictions);
            }
        }
    }

    if let Ok(db) = db_state.read() {
        if let Ok(snapshot) = load_graph_snapshot(&db) {
            let _ = app.emit("brain://graph-synced", &snapshot);
        }
    }
}

pub async fn run_ipc_server_loop<F>(endpoint: &str, on_message: F) -> std::io::Result<()>
where
    F: Fn(IpcEventMessage) + Send + Sync + 'static,
{
    let handler = Arc::new(on_message);

    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ServerOptions;

        let mut server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(endpoint)?;

        loop {
            server.connect().await?;
            let connected = server;
            server = ServerOptions::new().create(endpoint)?;

            let cb = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut lines = BufReader::new(connected).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Ok(msg) = serde_json::from_str::<IpcEventMessage>(line.trim()) {
                        cb(msg);
                    }
                }
            });
        }
    }

    #[cfg(not(windows))]
    {
        use tokio::net::UnixListener;

        let _ = std::fs::remove_file(endpoint);
        let listener = UnixListener::bind(endpoint)?;

        loop {
            let (stream, _) = listener.accept().await?;
            let cb = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut lines = BufReader::new(stream).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Ok(msg) = serde_json::from_str::<IpcEventMessage>(line.trim()) {
                        cb(msg);
                    }
                }
            });
        }
    }
}
