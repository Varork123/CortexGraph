use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::db::queries::{
    commit_node, compute_file_hash, load_all_nodes_conn, update_node, CommitNodeInput,
    EdgeRelation, NodeType, UpdateNodeInput,
};
use crate::db::{BrainDatabase, DbError};

const MAX_SCAN_DEPTH: usize = 5;
const MAX_SCAN_FILES: usize = 2500;

const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    ".git",
    ".hg",
    ".svn",
    "dist",
    "build",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".idea",
    ".vscode",
    ".antigravity",
    "coverage",
    ".turbo",
    ".cache",
    "out",
    ".cargo",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageStat {
    pub language: String,
    pub files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectZoneSummary {
    pub path: String,
    pub role: String,
    pub file_count: usize,
    pub primary_language: String,
    pub sample_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectScanReport {
    pub project_name: String,
    pub root_path: String,
    pub languages: Vec<LanguageStat>,
    pub frameworks: Vec<String>,
    pub manifests: Vec<String>,
    pub entry_points: Vec<String>,
    pub key_zones: Vec<ProjectZoneSummary>,
    pub total_files_scanned: usize,
    pub ignored_dirs_skipped: usize,
    pub committed_node_ids: Vec<String>,
    pub updated_node_ids: Vec<String>,
    pub passport_markdown: String,
}

struct ZoneAccum {
    file_count: usize,
    lang_counts: HashMap<String, usize>,
    sample_file: Option<String>,
}

pub fn scan_project_structure(
    db: &BrainDatabase,
    root_dir: &Path,
    commit_to_brain: bool,
) -> Result<ProjectScanReport, DbError> {
    if !root_dir.exists() || !root_dir.is_dir() {
        return Err(DbError::QueryFailed(format!(
            "project folder does not exist: {}",
            root_dir.display()
        )));
    }

    let root_canonical = root_dir
        .canonicalize()
        .unwrap_or_else(|_| root_dir.to_path_buf());
    let mut project_name = root_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project")
        .to_string();

    let mut total_files_scanned = 0_usize;
    let mut ignored_dirs_skipped = 0_usize;
    let mut lang_counts: HashMap<String, usize> = HashMap::new();
    let mut manifests: Vec<String> = Vec::new();
    let mut entry_points: Vec<String> = Vec::new();
    let mut frameworks: Vec<String> = Vec::new();
    let mut framework_set: HashSet<String> = HashSet::new();
    let mut zones: BTreeMap<String, ZoneAccum> = BTreeMap::new();
    let mut primary_manifest_rel: Option<String> = None;

    let mut stack: Vec<(PathBuf, usize)> = vec![(root_canonical.clone(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if total_files_scanned >= MAX_SCAN_FILES {
            break;
        }
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = read_dir.flatten().map(|e| e.path()).collect();
        entries.sort();

        for path in entries {
            if total_files_scanned >= MAX_SCAN_FILES {
                break;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };

            if path.is_dir() {
                if is_ignored_dir(name) {
                    ignored_dirs_skipped += 1;
                    continue;
                }
                if depth < MAX_SCAN_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }

            if !path.is_file() {
                continue;
            }
            total_files_scanned += 1;

            let rel = path
                .strip_prefix(&root_canonical)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");

            if is_manifest_file(name) {
                manifests.push(rel.clone());
                if primary_manifest_rel.is_none()
                    || matches!(
                        name,
                        "Cargo.toml" | "package.json" | "pyproject.toml" | "default.project.json"
                    )
                {
                    primary_manifest_rel = Some(rel.clone());
                }
                inspect_manifest(
                    &path,
                    name,
                    &mut project_name,
                    &mut frameworks,
                    &mut framework_set,
                );
            }

            if is_entry_point(&rel, name) && entry_points.len() < 12 {
                entry_points.push(rel.clone());
            }

            if let Some(lang) = classify_language(&path, name) {
                *lang_counts.entry(lang.to_string()).or_insert(0) += 1;
                if lang == "Luau" {
                    add_framework(&mut frameworks, &mut framework_set, "Roblox / Luau");
                } else if lang == "Svelte" {
                    add_framework(&mut frameworks, &mut framework_set, "Svelte");
                }

                let zone_key = extract_zone_key(&rel);
                let z = zones.entry(zone_key).or_insert_with(|| ZoneAccum {
                    file_count: 0,
                    lang_counts: HashMap::new(),
                    sample_file: None,
                });
                z.file_count += 1;
                *z.lang_counts.entry(lang.to_string()).or_insert(0) += 1;
                if z.sample_file.is_none() || is_entry_point(&rel, name) {
                    z.sample_file = Some(rel);
                }
            }
        }
    }

    manifests.sort();
    manifests.dedup();
    entry_points.sort();
    entry_points.dedup();

    let mut languages: Vec<LanguageStat> = lang_counts
        .into_iter()
        .map(|(language, files)| LanguageStat { language, files })
        .collect();
    languages.sort_by(|a, b| b.files.cmp(&a.files).then_with(|| a.language.cmp(&b.language)));

    let mut key_zones: Vec<ProjectZoneSummary> = zones
        .into_iter()
        .filter(|(k, z)| k != "(root)" || z.file_count >= 1)
        .map(|(path, z)| {
            let primary_language = z
                .lang_counts
                .into_iter()
                .max_by_key(|(_, c)| *c)
                .map(|(l, _)| l)
                .unwrap_or_else(|| "Mixed".to_string());
            let role = infer_zone_role(&path, &primary_language);
            ProjectZoneSummary {
                path,
                role,
                file_count: z.file_count,
                primary_language,
                sample_file: z.sample_file,
            }
        })
        .collect();
    key_zones.sort_by(|a, b| {
        b.file_count
            .cmp(&a.file_count)
            .then_with(|| a.path.cmp(&b.path))
    });
    key_zones.truncate(8);

    let passport_markdown = build_passport_markdown(
        &project_name,
        root_dir,
        &languages,
        &frameworks,
        &manifests,
        &entry_points,
        &key_zones,
        total_files_scanned,
        ignored_dirs_skipped,
    );

    let mut committed_node_ids = Vec::new();
    let mut updated_node_ids = Vec::new();

    if commit_to_brain {
        let existing_nodes = db.with_conn(|conn| load_all_nodes_conn(conn))?;
        let passport_title = format!("Паспорт проекта: {project_name}");
        let primary_rel = primary_manifest_rel
            .clone()
            .or_else(|| entry_points.first().cloned());
        let primary_hash = primary_rel
            .as_deref()
            .and_then(|rel| compute_file_hash(&root_canonical.join(rel)));
        let tags = build_scan_tags(&languages, &frameworks);

        let passport_id = if let Some(existing) = existing_nodes.iter().find(|n| {
            n.title.eq_ignore_ascii_case(&passport_title)
                || (n.source_kind == "scan" && n.title.starts_with("Паспорт проекта:"))
        }) {
            update_node(
                db,
                &existing.id,
                UpdateNodeInput {
                    title: Some(passport_title),
                    content: Some(passport_markdown.clone()),
                    node_type: Some(NodeType::Core),
                    pinned: Some(true),
                    file_path: primary_rel,
                    file_hash: primary_hash,
                    source_kind: Some("scan".to_string()),
                    confidence: Some(0.95),
                    tags: Some(tags.clone()),
                },
            )?;
            updated_node_ids.push(existing.id.clone());
            existing.id.clone()
        } else {
            let committed = commit_node(
                db,
                CommitNodeInput {
                    title: passport_title,
                    content: passport_markdown.clone(),
                    node_type: NodeType::Core,
                    pinned: Some(true),
                    link_to_id: None,
                    relation: None,
                    file_path: primary_rel,
                    file_hash: primary_hash,
                    source_kind: Some("scan".to_string()),
                    confidence: Some(0.95),
                    tags: Some(tags.clone()),
                },
            )?;
            committed_node_ids.push(committed.node.id.clone());
            committed.node.id
        };

        // Upsert up to 4 most significant architectural zones
        for zone in key_zones.iter().filter(|z| z.path != "(root)").take(4) {
            let zone_title = format!("Модуль проекта: {}", zone.path);
            let zone_content = format!(
                "Зона `{}` ({}) — {} файл(ов), основной язык: `{}`.{}\n\n#architecture #scan",
                zone.path,
                zone.role,
                zone.file_count,
                zone.primary_language,
                zone.sample_file
                    .as_deref()
                    .map(|f| format!("\nКлючевой файл: `{f}`."))
                    .unwrap_or_default()
            );
            let zone_hash = zone
                .sample_file
                .as_deref()
                .and_then(|rel| compute_file_hash(&root_canonical.join(rel)));

            if let Some(existing) = existing_nodes
                .iter()
                .find(|n| n.title.eq_ignore_ascii_case(&zone_title))
            {
                update_node(
                    db,
                    &existing.id,
                    UpdateNodeInput {
                        title: Some(zone_title),
                        content: Some(zone_content),
                        node_type: Some(NodeType::Semantic),
                        pinned: Some(existing.pinned),
                        file_path: zone.sample_file.clone(),
                        file_hash: zone_hash,
                        source_kind: Some("scan".to_string()),
                        confidence: Some(0.88),
                        tags: Some(tags.clone()),
                    },
                )?;
                updated_node_ids.push(existing.id.clone());
            } else {
                let committed = commit_node(
                    db,
                    CommitNodeInput {
                        title: zone_title,
                        content: zone_content,
                        node_type: NodeType::Semantic,
                        pinned: Some(false),
                        link_to_id: Some(passport_id.clone()),
                        relation: Some(EdgeRelation::PartOf),
                        file_path: zone.sample_file.clone(),
                        file_hash: zone_hash,
                        source_kind: Some("scan".to_string()),
                        confidence: Some(0.88),
                        tags: Some(tags.clone()),
                    },
                )?;
                committed_node_ids.push(committed.node.id);
            }
        }
    }

    Ok(ProjectScanReport {
        project_name,
        root_path: root_dir.display().to_string(),
        languages,
        frameworks,
        manifests,
        entry_points,
        key_zones,
        total_files_scanned,
        ignored_dirs_skipped,
        committed_node_ids,
        updated_node_ids,
        passport_markdown,
    })
}

fn is_ignored_dir(name: &str) -> bool {
    let lower = name.to_lowercase();
    IGNORED_DIRS.iter().any(|d| *d == lower)
}

fn is_manifest_file(name: &str) -> bool {
    matches!(
        name,
        "Cargo.toml"
            | "package.json"
            | "pyproject.toml"
            | "requirements.txt"
            | "go.mod"
            | "default.project.json"
            | "wally.toml"
            | "tauri.conf.json"
            | "tsconfig.json"
            | "vite.config.ts"
            | "vite.config.js"
            | "docker-compose.yml"
            | "docker-compose.yaml"
    )
}

fn is_entry_point(rel: &str, name: &str) -> bool {
    matches!(
        name,
        "main.rs"
            | "lib.rs"
            | "main.ts"
            | "index.ts"
            | "App.svelte"
            | "main.py"
            | "app.py"
            | "server.ts"
            | "init.server.luau"
            | "init.client.luau"
            | "init.luau"
    ) || rel.ends_with("src/main.rs")
        || rel.ends_with("src/lib.rs")
        || rel.ends_with("src/App.svelte")
}

fn classify_language(path: &Path, name: &str) -> Option<&'static str> {
    if name.ends_with(".server.luau") || name.ends_with(".client.luau") {
        return Some("Luau");
    }
    let ext = path.extension()?.to_str()?.to_lowercase();
    match ext.as_str() {
        "rs" => Some("Rust"),
        "ts" | "tsx" => Some("TypeScript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("JavaScript"),
        "svelte" => Some("Svelte"),
        "py" => Some("Python"),
        "luau" | "lua" => Some("Luau"),
        "go" => Some("Go"),
        "sql" => Some("SQL"),
        "css" | "scss" => Some("CSS"),
        "html" => Some("HTML"),
        "toml" | "yaml" | "yml" | "json" => Some("Config"),
        "md" => Some("Markdown"),
        _ => None,
    }
}

fn extract_zone_key(rel: &str) -> String {
    let parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 1 {
        return "(root)".to_string();
    }
    if parts.len() >= 3 && matches!(parts[0], "src" | "src-tauri" | "app" | "packages" | "apps") {
        if parts[1] == "src" && parts.len() >= 4 {
            return format!("{}/{}/{}", parts[0], parts[1], parts[2]);
        }
        return format!("{}/{}", parts[0], parts[1]);
    }
    parts[0].to_string()
}

fn infer_zone_role(path: &str, primary_lang: &str) -> String {
    let lower = path.to_lowercase();
    if lower.contains("src-tauri") || lower.contains("backend") || lower.contains("server") {
        return "Backend / Core Engine".to_string();
    }
    if lower.contains("components") || lower.contains("ui") || lower.contains("views") {
        return "Frontend UI Components".to_string();
    }
    if lower.contains("stores") || lower.contains("state") {
        return "State Management".to_string();
    }
    if lower.contains("mcp") {
        return "MCP / Agent Bridge".to_string();
    }
    if lower.contains("db") || lower.contains("database") || lower.contains("migrations") {
        return "Database & Storage".to_string();
    }
    if lower.contains("docs") {
        return "Documentation".to_string();
    }
    if lower.contains("tests") || lower.contains("spec") {
        return "Tests".to_string();
    }
    if lower.contains("replicatedstorage") || lower.contains("serverscriptservice") {
        return "Roblox Game Architecture".to_string();
    }
    format!("{primary_lang} Module")
}

fn add_framework(out: &mut Vec<String>, seen: &mut HashSet<String>, label: &str) {
    if seen.insert(label.to_string()) {
        out.push(label.to_string());
    }
}

fn inspect_manifest(
    path: &Path,
    file_name: &str,
    project_name: &mut String,
    frameworks: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return;
    };

    if file_name == "Cargo.toml" {
        add_framework(frameworks, seen, "Rust / Cargo");
        if raw.contains("tauri") {
            add_framework(frameworks, seen, "Tauri v2");
        }
        if raw.contains("rusqlite") {
            add_framework(frameworks, seen, "SQLite (rusqlite)");
        }
        if raw.contains("sqlite-vec") {
            add_framework(frameworks, seen, "sqlite-vec");
        }
        if raw.contains("tokio") {
            add_framework(frameworks, seen, "Tokio");
        }
        if raw.contains("axum") {
            add_framework(frameworks, seen, "Axum");
        }
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("name") {
                if let Some((_, val)) = rest.split_once('=') {
                    let clean = val.trim().trim_matches('"').trim_matches('\'');
                    if !clean.is_empty() && clean != "cortexgraph_lib" {
                        *project_name = clean.to_string();
                        break;
                    }
                }
            }
        }
    } else if file_name == "package.json" {
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(name) = parsed.get("name").and_then(|v| v.as_str()) {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    *project_name = trimmed.to_string();
                }
            }
            let dep_blob = format!(
                "{} {}",
                parsed.get("dependencies").cloned().unwrap_or_default(),
                parsed.get("devDependencies").cloned().unwrap_or_default()
            )
            .to_lowercase();

            if dep_blob.contains("svelte") {
                add_framework(frameworks, seen, "Svelte");
            }
            if dep_blob.contains("react") {
                add_framework(frameworks, seen, "React");
            }
            if dep_blob.contains("next") {
                add_framework(frameworks, seen, "Next.js");
            }
            if dep_blob.contains("vue") {
                add_framework(frameworks, seen, "Vue");
            }
            if dep_blob.contains("tailwindcss") {
                add_framework(frameworks, seen, "Tailwind CSS");
            }
            if dep_blob.contains("vite") {
                add_framework(frameworks, seen, "Vite");
            }
            if dep_blob.contains("@tauri-apps") {
                add_framework(frameworks, seen, "Tauri");
            }
            if dep_blob.contains("typescript") {
                add_framework(frameworks, seen, "TypeScript");
            }
        }
    } else if file_name == "pyproject.toml" {
        add_framework(frameworks, seen, "Python");
        let lower = raw.to_lowercase();
        if lower.contains("fastapi") {
            add_framework(frameworks, seen, "FastAPI");
        }
        if lower.contains("django") {
            add_framework(frameworks, seen, "Django");
        }
        if lower.contains("pytest") {
            add_framework(frameworks, seen, "pytest");
        }
    } else if file_name == "default.project.json" {
        add_framework(frameworks, seen, "Rojo (Roblox)");
    } else if file_name == "wally.toml" {
        add_framework(frameworks, seen, "Wally (Luau)");
    }
}

fn build_scan_tags(languages: &[LanguageStat], frameworks: &[String]) -> String {
    let mut tags: Vec<String> = vec!["scan".to_string(), "architecture".to_string()];
    for l in languages.iter().take(4) {
        let slug = l.language.to_lowercase().replace(' ', "-");
        if slug != "config" && slug != "markdown" && !tags.contains(&slug) {
            tags.push(slug);
        }
    }
    for fw in frameworks.iter().take(4) {
        if let Some(first) = fw.split(|c: char| !c.is_alphanumeric()).next() {
            let slug = first.to_lowercase();
            if slug.chars().count() >= 2 && !tags.contains(&slug) {
                tags.push(slug);
            }
        }
    }
    tags.join(",")
}

#[allow(clippy::too_many_arguments)]
fn build_passport_markdown(
    project_name: &str,
    root_dir: &Path,
    languages: &[LanguageStat],
    frameworks: &[String],
    manifests: &[String],
    entry_points: &[String],
    key_zones: &[ProjectZoneSummary],
    total_files_scanned: usize,
    ignored_dirs_skipped: usize,
) -> String {
    let lang_line = if languages.is_empty() {
        "не определены".to_string()
    } else {
        languages
            .iter()
            .take(6)
            .map(|l| format!("{} ({})", l.language, l.files))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let fw_line = if frameworks.is_empty() {
        "не обнаружены".to_string()
    } else {
        frameworks.join(", ")
    };

    let manifests_line = if manifests.is_empty() {
        "—".to_string()
    } else {
        manifests
            .iter()
            .take(6)
            .map(|m| format!("`{m}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let entry_line = if entry_points.is_empty() {
        "—".to_string()
    } else {
        entry_points
            .iter()
            .take(6)
            .map(|e| format!("`{e}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let zones_block = if key_zones.is_empty() {
        "- (корневой каталог)".to_string()
    } else {
        key_zones
            .iter()
            .take(6)
            .map(|z| {
                format!(
                    "- `{}` — {} ({} ф., {})",
                    z.path, z.role, z.file_count, z.primary_language
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    format!(
        "Проект: **{}**\nКорень: `{}`\nПросканировано файлов: {} (пропущено служебных папок: {})\n\n- **Языки:** {}\n- **Стек / фреймворки:** {}\n- **Манифесты:** {}\n- **Точки входа:** {}\n\n### Ключевые зоны\n{}\n\n#passport #architecture #scan",
        project_name,
        root_dir.display(),
        total_files_scanned,
        ignored_dirs_skipped,
        lang_line,
        fw_line,
        manifests_line,
        entry_line,
        zones_block
    )
}
