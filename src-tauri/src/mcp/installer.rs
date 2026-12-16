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
    pub installed: bool,
    pub up_to_date: bool,
    pub snippet_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpInstallSummary {
    pub binary_path: String,
    pub clients: Vec<McpClientStatus>,
}

pub fn resolve_cortexgraph_binary_path() -> String {
    std::env::current_exe()
        .ok()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "cortexgraph.exe".to_string())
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
    let config_exists = path.exists();
    let mut installed = false;
    let mut up_to_date = false;

    if config_exists {
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw) {
                if let Some(Value::Object(servers)) = root.get(client.servers_key()) {
                    if let Some(Value::Object(entry)) = servers.get("cortexgraph") {
                        installed = true;
                        let cmd_matches = entry
                            .get("command")
                            .and_then(Value::as_str)
                            .is_some_and(|c| c == binary_path);
                        let args_match = entry
                            .get("args")
                            .and_then(Value::as_array)
                            .is_some_and(|arr| {
                                arr.iter().any(|v| v.as_str() == Some("--mcp-stdio"))
                            });
                        up_to_date = cmd_matches && args_match;
                    }
                }
            }
        }
    }

    McpClientStatus {
        id: client.id().to_string(),
        name: client.display_name().to_string(),
        config_path: path.display().to_string(),
        config_exists,
        installed,
        up_to_date,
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
    let mut root_obj: Map<String, Value> = if path.exists() {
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

    Ok(inspect_client_at_path(client, path, binary_path))
}

pub fn get_all_client_statuses() -> McpInstallSummary {
    let binary_path = resolve_cortexgraph_binary_path();
    let mut clients = Vec::new();
    for &client in SupportedClient::all() {
        if let Ok(path) = client.config_path() {
            clients.push(inspect_client_at_path(client, &path, &binary_path));
        }
    }
    McpInstallSummary {
        binary_path,
        clients,
    }
}

pub fn install_client_by_id(client_id: &str) -> Result<McpClientStatus, InstallerError> {
    let client = SupportedClient::from_id(client_id)?;
    let path = client.config_path()?;
    let binary_path = resolve_cortexgraph_binary_path();
    install_client_at_path(client, &path, &binary_path)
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
