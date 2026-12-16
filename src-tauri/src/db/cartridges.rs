use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use super::DbError;

const MAX_RECENT_CARTRIDGES: usize = 12;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CartridgeRegistry {
    pub active_path: String,
    pub recent_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CartridgeProfileInfo {
    pub path: String,
    pub name: String,
    pub exists: bool,
    pub size_bytes: u64,
    pub node_count: u64,
    pub is_active: bool,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CartridgeRegistrySummary {
    pub active_path: String,
    pub active_name: String,
    pub default_path: String,
    pub cartridges_dir: String,
    pub cartridges: Vec<CartridgeProfileInfo>,
}

pub fn sanitize_cartridge_slug(raw_name: &str) -> String {
    let trimmed = raw_name.trim().trim_end_matches(".brain");
    let mut slug = String::with_capacity(trimmed.len());
    let mut prev_dash = false;

    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if matches!(ch, '-' | '_' | ' ') && !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }

    let cleaned = slug.trim_matches('-').to_string();
    if cleaned.is_empty() {
        "project-brain".to_string()
    } else {
        cleaned
    }
}

pub fn registry_file_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("cartridges.json")
}

pub fn cartridges_folder_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("cartridges")
}

pub fn load_registry(app_data_dir: &Path, default_brain_path: &Path) -> CartridgeRegistry {
    let reg_path = registry_file_path(app_data_dir);
    let default_str = default_brain_path.display().to_string();

    if let Ok(raw) = std::fs::read_to_string(&reg_path) {
        if let Ok(mut parsed) = serde_json::from_str::<CartridgeRegistry>(&raw) {
            if parsed.active_path.trim().is_empty() {
                parsed.active_path = default_str.clone();
            }
            if !parsed
                .recent_paths
                .iter()
                .any(|p| paths_equal(p, &default_str))
            {
                parsed.recent_paths.push(default_str);
            }
            return parsed;
        }
    }

    CartridgeRegistry {
        active_path: default_str.clone(),
        recent_paths: vec![default_str],
    }
}

pub fn save_registry(
    app_data_dir: &Path,
    registry: &CartridgeRegistry,
) -> Result<(), DbError> {
    let reg_path = registry_file_path(app_data_dir);
    if let Some(parent) = reg_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| DbError::QueryFailed(err.to_string()))?;
    }
    let json = serde_json::to_string_pretty(registry)
        .map_err(|err| DbError::QueryFailed(err.to_string()))?;
    std::fs::write(&reg_path, format!("{json}\n"))
        .map_err(|err| DbError::QueryFailed(err.to_string()))?;
    Ok(())
}

pub fn record_recent_path(registry: &mut CartridgeRegistry, path: &Path, set_active: bool) {
    let path_str = path.display().to_string();
    registry.recent_paths.retain(|p| !paths_equal(p, &path_str));
    registry.recent_paths.insert(0, path_str.clone());
    registry.recent_paths.truncate(MAX_RECENT_CARTRIDGES);
    if set_active {
        registry.active_path = path_str;
    }
}

pub fn build_registry_summary(
    app_data_dir: &Path,
    default_brain_path: &Path,
    active_brain_path: &Path,
) -> CartridgeRegistrySummary {
    let mut registry = load_registry(app_data_dir, default_brain_path);
    record_recent_path(&mut registry, active_brain_path, true);

    let default_str = default_brain_path.display().to_string();
    let active_str = active_brain_path.display().to_string();
    let active_name = active_brain_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("default.brain")
        .to_string();

    let mut profiles = Vec::with_capacity(registry.recent_paths.len());
    for entry_path in &registry.recent_paths {
        let p = PathBuf::from(entry_path);
        let exists = p.exists();
        let size_bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let node_count = if exists {
            read_node_count_readonly(&p).unwrap_or(0)
        } else {
            0
        };
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown.brain")
            .to_string();

        profiles.push(CartridgeProfileInfo {
            path: entry_path.clone(),
            name,
            exists,
            size_bytes,
            node_count,
            is_active: paths_equal(entry_path, &active_str),
            is_default: paths_equal(entry_path, &default_str),
        });
    }

    CartridgeRegistrySummary {
        active_path: active_str,
        active_name,
        default_path: default_str,
        cartridges_dir: cartridges_folder_path(app_data_dir).display().to_string(),
        cartridges: profiles,
    }
}

fn read_node_count_readonly(path: &Path) -> Option<u64> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM nodes", [], |row| row.get(0))
        .ok()?;
    Some(count.max(0) as u64)
}

fn paths_equal(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        a.eq_ignore_ascii_case(b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}
