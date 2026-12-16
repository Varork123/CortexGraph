use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum InstallerError {
    #[error("unsupported agent client: {0}")]
    UnsupportedClient(String),
    #[error("could not determine config directory for {0}")]
    MissingHomeDir(String),
    #[error("existing MCP config at {path} is not valid JSON ({reason}); refusing to overwrite")]
    InvalidJson { path: PathBuf, reason: String },
    #[error("failed to write MCP config at {path}: {reason}")]
    WriteFailed { path: PathBuf, reason: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SupportedClient {
    ClaudeDesktop,
    ClaudeCode,
    Cursor,
    Vscode,
    Antigravity,
}

impl SupportedClient {
    pub fn all() -> &'static [Self] {
        &[
            Self::ClaudeDesktop,
            Self::ClaudeCode,
            Self::Cursor,
            Self::Vscode,
            Self::Antigravity,
        ]
    }

    pub fn from_id(id: &str) -> Result<Self, InstallerError> {
        match id {
            "claude_desktop" => Ok(Self::ClaudeDesktop),
            "claude_code" => Ok(Self::ClaudeCode),
            "cursor" => Ok(Self::Cursor),
            "vscode" => Ok(Self::Vscode),
            "antigravity" => Ok(Self::Antigravity),
            other => Err(InstallerError::UnsupportedClient(other.to_string())),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeDesktop => "claude_desktop",
            Self::ClaudeCode => "claude_code",
            Self::Cursor => "cursor",
            Self::Vscode => "vscode",
            Self::Antigravity => "antigravity",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeDesktop => "Claude Desktop",
            Self::ClaudeCode => "Claude Code",
            Self::Cursor => "Cursor",
            Self::Vscode => "VS Code (MCP)",
            Self::Antigravity => "Antigravity",
        }
    }

    pub fn servers_key(self) -> &'static str {
        match self {
            Self::Vscode => "servers",
            _ => "mcpServers",
        }
    }

    pub fn config_path(self) -> Result<PathBuf, InstallerError> {
        let user_profile = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .ok_or_else(|| InstallerError::MissingHomeDir(self.display_name().to_string()))?;

        #[cfg(windows)]
        let app_data = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| user_profile.join("AppData").join("Roaming"));

        #[cfg(not(windows))]
        let app_data = user_profile.join(".config");

        Ok(match self {
            Self::ClaudeDesktop => {
                #[cfg(target_os = "macos")]
                {
                    user_profile
                        .join("Library")
                        .join("Application Support")
                        .join("Claude")
                        .join("claude_desktop_config.json")
                }
                #[cfg(not(target_os = "macos"))]
                {
                    app_data.join("Claude").join("claude_desktop_config.json")
                }
            }
            Self::ClaudeCode => user_profile.join(".claude.json"),
            Self::Cursor => user_profile.join(".cursor").join("mcp.json"),
            Self::Vscode => app_data.join("Code").join("User").join("mcp.json"),
            Self::Antigravity => user_profile
                .join(".gemini")
                .join("antigravity")
                .join("mcp_config.json"),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpClientStatus {
    pub id: String,
    pub name: String,
    pub config_path: String,
    pub config_exists: bool,
    pub client_dir_exists: bool,
    pub installed: bool,
    pub up_to_date: bool,
    pub connected: bool,
    pub configured_command: Option<String>,
    pub configured_binary_exists: bool,
    pub configured_is_debug: bool,
    pub has_mcp_stdio_arg: bool,
    pub created_from_scratch: bool,
    pub snippet_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpInstallSummary {
    pub binary_path: String,
    pub is_debug_binary: bool,
    pub release_binary_available: bool,
    pub active_brain_path: String,
    pub active_project_path: Option<String>,
    pub clients: Vec<McpClientStatus>,
}

#[derive(Debug, Clone)]
pub struct BinaryResolution {
    pub binary_path: String,
    pub is_debug_binary: bool,
    pub release_binary_available: bool,
}

pub fn is_debug_path(path_str: &str) -> bool {
    let norm = path_str.replace('\\', "/").to_lowercase();
    norm.contains("/target/debug/")
}

fn normalize_exe_path(p: &str) -> String {
    let norm = p.trim().replace('\\', "/");
    #[cfg(windows)]
    {
        norm.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        norm
    }
}

pub fn resolve_binary_info() -> BinaryResolution {
    let exe_name = if cfg!(windows) {
        "cortexgraph.exe"
    } else {
        "cortexgraph"
    };

    if let Ok(current_exe) = std::env::current_exe() {
        let current_str = current_exe.display().to_string();

        // Check for a release sibling binary when running from target/debug (or cargo test deps)
        let mut search_ancestor = current_exe.parent();
        for _ in 0..3 {
            let Some(dir) = search_ancestor else {
                break;
            };
            if dir.file_name().and_then(|n| n.to_str()) == Some("target") {
                let release_candidate = dir.join("release").join(exe_name);
                if release_candidate.is_file() {
                    return BinaryResolution {
                        binary_path: release_candidate.display().to_string(),
                        is_debug_binary: false,
                        release_binary_available: true,
                    };
                }
            }
            search_ancestor = dir.parent();
        }

        // Fallback: check local repo src-tauri/target/release during tests/dev
        let repo_release = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("release")
            .join(exe_name);
        if repo_release.is_file() {
            return BinaryResolution {
                binary_path: repo_release.display().to_string(),
                is_debug_binary: false,
                release_binary_available: true,
            };
        }

        let is_dbg = is_debug_path(&current_str) || cfg!(debug_assertions);
        return BinaryResolution {
            binary_path: current_str,
            is_debug_binary: is_dbg,
            release_binary_available: !is_dbg,
        };
    }

    BinaryResolution {
        binary_path: exe_name.to_string(),
        is_debug_binary: cfg!(debug_assertions),
        release_binary_available: !cfg!(debug_assertions),
    }
}

pub fn resolve_cortexgraph_binary_path() -> String {
    resolve_binary_info().binary_path
}

/// Generates a compact JSON-RPC MCP entry for agent client configuration files.
pub fn build_mcp_entry(client: SupportedClient, binary_path: &str) -> Value {
    match client {
        SupportedClient::Vscode => json!({
            "type": "stdio",
            "command": binary_path,
            "args": ["--mcp-stdio"]
        }),
        _ => json!({
            "command": binary_path,
            "args": ["--mcp-stdio"]
        }),
    }
}

pub fn build_snippet_json(client: SupportedClient, binary_path: &str) -> String {
    let entry = build_mcp_entry(client, binary_path);
    let wrapper = json!({
        client.servers_key(): {
            "cortexgraph": entry
        }
    });
    serde_json::to_string_pretty(&wrapper).unwrap_or_default()
}

pub fn inspect_client_at_path(
    client: SupportedClient,
    path: &Path,
    binary_path: &str,
) -> McpClientStatus {
    inspect_client_internal(client, path, binary_path, false)
}

fn inspect_client_internal(
    client: SupportedClient,
    path: &Path,
    binary_path: &str,
    just_created_from_scratch: bool,
) -> McpClientStatus {
    let config_exists = path.exists();
    let client_dir_exists = path.parent().is_some_and(|p| p.exists());
    let mut installed = false;
    let mut up_to_date = false;
    let mut configured_command: Option<String> = None;
    let mut configured_binary_exists = false;
    let mut configured_is_debug = false;
    let mut has_mcp_stdio_arg = false;
    let mut synthetic_only_cortexgraph = false;

    if config_exists {
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw) {
                if let Some(Value::Object(servers)) = root.get(client.servers_key()) {
                    if let Some(Value::Object(entry)) = servers.get("cortexgraph") {
                        configured_command = entry
                            .get("command")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string);

                        has_mcp_stdio_arg = entry
                            .get("args")
                            .and_then(Value::as_array)
                            .is_some_and(|arr| {
                                arr.iter().any(|v| v.as_str() == Some("--mcp-stdio"))
                            });

                        if let Some(ref cmd) = configured_command {
                            configured_binary_exists = Path::new(cmd).is_file();
                            configured_is_debug = is_debug_path(cmd);
                        }

                        installed = configured_command.is_some() && has_mcp_stdio_arg;
                        let cmd_matches = configured_command
                            .as_deref()
                            .is_some_and(|c| normalize_exe_path(c) == normalize_exe_path(binary_path));
                        up_to_date = installed && cmd_matches;

                        synthetic_only_cortexgraph =
                            root.len() == 1 && servers.len() == 1 && servers.contains_key("cortexgraph");
                    }
                }
            }
        }
    }

    let connected = config_exists && installed && up_to_date && configured_binary_exists;

    McpClientStatus {
        id: client.id().to_string(),
        name: client.display_name().to_string(),
        config_path: path.display().to_string(),
        config_exists,
        client_dir_exists,
        installed,
        up_to_date,
        connected,
        configured_command,
        configured_binary_exists,
        configured_is_debug,
        has_mcp_stdio_arg,
        created_from_scratch: just_created_from_scratch || synthetic_only_cortexgraph,
        snippet_json: build_snippet_json(client, binary_path),
    }
}

/// Safely merges `cortexgraph` into an existing (or new) JSON config file without
/// overwriting unrelated top-level keys or other MCP servers.
pub fn install_client_at_path(
    client: SupportedClient,
    path: &Path,
    binary_path: &str,
) -> Result<McpClientStatus, InstallerError> {
    let existed_before = path.exists();
    let mut root_obj: Map<String, Value> = if existed_before {
        let raw = std::fs::read_to_string(path).map_err(|err| InstallerError::WriteFailed {
            path: path.to_path_buf(),
            reason: err.to_string(),
        })?;

        if raw.trim().is_empty() {
            Map::new()
        } else {
            let parsed: Value =
                serde_json::from_str(&raw).map_err(|err| InstallerError::InvalidJson {
                    path: path.to_path_buf(),
                    reason: err.to_string(),
                })?;
            match parsed {
                Value::Object(map) => map,
                _ => {
                    return Err(InstallerError::InvalidJson {
                        path: path.to_path_buf(),
                        reason: "root JSON value must be an object".to_string(),
                    })
                }
            }
        }
    } else {
        Map::new()
    };

    let servers_key = client.servers_key().to_string();
    let mut servers_map = match root_obj.remove(&servers_key) {
        Some(Value::Object(existing)) => existing,
        Some(_) => {
            return Err(InstallerError::InvalidJson {
                path: path.to_path_buf(),
                reason: format!("'{servers_key}' must be a JSON object"),
            })
        }
        None => Map::new(),
    };

    servers_map.insert(
        "cortexgraph".to_string(),
        build_mcp_entry(client, binary_path),
    );
    root_obj.insert(servers_key, Value::Object(servers_map));

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| InstallerError::WriteFailed {
            path: path.to_path_buf(),
            reason: err.to_string(),
        })?;
    }

    let mut formatted = serde_json::to_string_pretty(&Value::Object(root_obj)).map_err(|err| {
        InstallerError::WriteFailed {
            path: path.to_path_buf(),
            reason: err.to_string(),
        }
    })?;
    formatted.push('\n');

    std::fs::write(path, formatted).map_err(|err| InstallerError::WriteFailed {
        path: path.to_path_buf(),
        reason: err.to_string(),
    })?;

    Ok(inspect_client_internal(
        client,
        path,
        binary_path,
        !existed_before,
    ))
}

/// Safely removes `cortexgraph` from a client's JSON config file while keeping all other
/// servers and top-level settings untouched.
pub fn uninstall_client_at_path(
    client: SupportedClient,
    path: &Path,
    binary_path: &str,
) -> Result<McpClientStatus, InstallerError> {
    if !path.exists() {
        return Ok(inspect_client_at_path(client, path, binary_path));
    }

    let raw = std::fs::read_to_string(path).map_err(|err| InstallerError::WriteFailed {
        path: path.to_path_buf(),
        reason: err.to_string(),
    })?;

    if raw.trim().is_empty() {
        return Ok(inspect_client_at_path(client, path, binary_path));
    }

    let parsed: Value = serde_json::from_str(&raw).map_err(|err| InstallerError::InvalidJson {
        path: path.to_path_buf(),
        reason: err.to_string(),
    })?;
    let mut root_obj = match parsed {
        Value::Object(map) => map,
        _ => {
            return Err(InstallerError::InvalidJson {
                path: path.to_path_buf(),
                reason: "root JSON value must be an object".to_string(),
            })
        }
    };

    let servers_key = client.servers_key().to_string();
    if let Some(Value::Object(mut servers_map)) = root_obj.remove(&servers_key) {
        servers_map.remove("cortexgraph");
        root_obj.insert(servers_key, Value::Object(servers_map));

        let mut formatted =
            serde_json::to_string_pretty(&Value::Object(root_obj)).map_err(|err| {
                InstallerError::WriteFailed {
                    path: path.to_path_buf(),
                    reason: err.to_string(),
                }
            })?;
        formatted.push('\n');

        std::fs::write(path, formatted).map_err(|err| InstallerError::WriteFailed {
            path: path.to_path_buf(),
            reason: err.to_string(),
        })?;
    }

    Ok(inspect_client_at_path(client, path, binary_path))
}

pub fn get_all_client_statuses() -> McpInstallSummary {
    get_all_client_statuses_with_brain(String::new(), None)
}

pub fn get_all_client_statuses_with_brain(
    active_brain_path: String,
    active_project_path: Option<String>,
) -> McpInstallSummary {
    let bin = resolve_binary_info();
    let mut clients = Vec::new();
    for &client in SupportedClient::all() {
        if let Ok(path) = client.config_path() {
            clients.push(inspect_client_at_path(client, &path, &bin.binary_path));
        }
    }
    McpInstallSummary {
        binary_path: bin.binary_path,
        is_debug_binary: bin.is_debug_binary,
        release_binary_available: bin.release_binary_available,
        active_brain_path,
        active_project_path,
        clients,
    }
}

pub fn install_client_by_id(client_id: &str) -> Result<McpClientStatus, InstallerError> {
    let client = SupportedClient::from_id(client_id)?;
    let path = client.config_path()?;
    let binary_path = resolve_cortexgraph_binary_path();
    install_client_at_path(client, &path, &binary_path)
}

pub fn uninstall_client_by_id(client_id: &str) -> Result<McpClientStatus, InstallerError> {
    let client = SupportedClient::from_id(client_id)?;
    let path = client.config_path()?;
    let binary_path = resolve_cortexgraph_binary_path();
    uninstall_client_at_path(client, &path, &binary_path)
}

pub fn install_all_clients() -> Result<Vec<McpClientStatus>, InstallerError> {
    let binary_path = resolve_cortexgraph_binary_path();
    let mut results = Vec::new();
    for &client in SupportedClient::all() {
        let path = client.config_path()?;
        results.push(install_client_at_path(client, &path, &binary_path)?);
    }
    Ok(results)
}
