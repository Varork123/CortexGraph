use thiserror::Error;

pub const EMBEDDING_DIM: usize = 384;

#[derive(Debug, Error)]
pub enum EmbedderError {
    #[error("embedding model initialization failed: {0}")]
    ModelInit(String),
    #[error("embedding inference failed: {0}")]
    Inference(String),
}

/// Lightweight local CPU embedding generator (384-dim).
/// Combines stopword-filtered tokens, CamelCase/snake_case sub-tokens, hashtag
/// anchors, morphological stems, bilingual RU/EN concept projections, and
/// character trigrams into a deterministic L2-normalized vector.
#[derive(Debug, Clone)]
pub struct LocalEmbedder {
    dimensions: usize,
}

impl LocalEmbedder {
    pub fn new() -> Result<Self, EmbedderError> {
        Ok(Self {
            dimensions: EMBEDDING_DIM,
        })
    }

    pub fn dimensions(&self) -> usize {
        self.dimensions
    }

    pub fn embed_text(&self, text: &str) -> Result<Vec<f32>, EmbedderError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(EmbedderError::Inference(
                "cannot embed empty memory content".to_string(),
            ));
        }

        let mut vec = vec![0.0_f32; self.dimensions];
        let normalized = trimmed.to_lowercase();

        // 1. Extract hashtag anchors (`#perf`, `#bugfix`, etc.)
        for raw_word in trimmed.split_whitespace() {
            if let Some(tag) = raw_word.strip_prefix('#') {
                let clean_tag: String = tag
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                    .collect();
                if clean_tag.chars().count() >= 2 {
                    let tag_key = format!("tag:{}", clean_tag.to_lowercase());
                    project_feature(&mut vec, tag_key.as_bytes(), 2.4);
                }
            }
        }

        // 2. Word tokens + CamelCase/snake_case sub-tokens + morphological stems + concept anchors
        for raw_ident in trimmed.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-') {
            let lower = raw_ident.to_lowercase();
            let char_len = lower.chars().count();
            if char_len < 2 || is_stopword(&lower) {
                continue;
            }

            project_feature(&mut vec, lower.as_bytes(), 2.0);
            project_stem_and_concepts(&mut vec, &lower);

            // Split CamelCase / snake_case / kebab-case into sub-tokens
            let subtokens = split_identifier_parts(raw_ident);
            if subtokens.len() > 1 {
                for sub in subtokens {
                    let sub_lower = sub.to_lowercase();
                    if sub_lower != lower
                        && sub_lower.chars().count() >= 2
                        && !is_stopword(&sub_lower)
                    {
                        project_feature(&mut vec, sub_lower.as_bytes(), 1.5);
                        project_stem_and_concepts(&mut vec, &sub_lower);
                    }
                }
            }
        }

        // 3. Character 3-gram features (weighted moderately so semantic tokens dominate)
        let chars: Vec<char> = normalized.chars().collect();
        if chars.len() >= 3 {
            for window in chars.windows(3) {
                let gram: String = window.iter().collect();
                if gram.trim().chars().count() >= 2 {
                    project_feature(&mut vec, gram.as_bytes(), 0.30);
                }
            }
        } else {
            project_feature(&mut vec, normalized.as_bytes(), 1.0);
        }

        l2_normalize(&mut vec);
        Ok(vec)
    }
}

fn project_stem_and_concepts(vec: &mut [f32], token_lower: &str) {
    let chars: Vec<char> = token_lower.chars().collect();
    if chars.len() >= 5 {
        let stem_len = if chars.len() >= 8 { 6 } else { 5 };
        let stem: String = chars[..stem_len].iter().collect();
        let stem_key = format!("st:{stem}");
        project_feature(vec, stem_key.as_bytes(), 1.1);
    }

    for (prefixes, concept) in CONCEPT_ANCHORS {
        if prefixes.iter().any(|p| token_lower.starts_with(p)) {
            project_feature(vec, concept.as_bytes(), 2.2);
        }
    }
}

/// Splits `SecurityGuard`, `lastSafeGroundCF`, `UIController`, `auto_hatch` into parts.
pub fn split_identifier_parts(ident: &str) -> Vec<String> {
    let mut parts = Vec::new();
    for seg in ident.split(|c: char| c == '_' || c == '-') {
        if seg.is_empty() {
            continue;
        }
        let chars: Vec<char> = seg.chars().collect();
        let mut start = 0;
        for i in 1..chars.len() {
            let prev = chars[i - 1];
            let curr = chars[i];
            let next = chars.get(i + 1).copied();
            let boundary = (prev.is_lowercase() && curr.is_uppercase())
                || (prev.is_uppercase()
                    && curr.is_uppercase()
                    && next.is_some_and(|n| n.is_lowercase()))
                || (prev.is_alphabetic() && curr.is_ascii_digit())
                || (prev.is_ascii_digit() && curr.is_alphabetic());
            if boundary {
                let piece: String = chars[start..i].iter().collect();
                if !piece.is_empty() {
                    parts.push(piece);
                }
                start = i;
            }
        }
        let tail: String = chars[start..].iter().collect();
        if !tail.is_empty() {
            parts.push(tail);
        }
    }
    parts
}

pub fn is_stopword(lower: &str) -> bool {
    matches!(
        lower,
        "и" | "в"
            | "во"
            | "на"
            | "по"
            | "из"
            | "за"
            | "от"
            | "до"
            | "со"
            | "не"
            | "ни"
            | "но"
            | "да"
            | "то"
            | "же"
            | "ли"
            | "бы"
            | "при"
            | "для"
            | "без"
            | "под"
            | "над"
            | "про"
            | "или"
            | "как"
            | "что"
            | "где"
            | "это"
            | "все"
            | "всё"
            | "так"
            | "уже"
            | "его"
            | "её"
            | "их"
            | "почему"
            | "когда"
            | "a"
            | "an"
            | "the"
            | "in"
            | "on"
            | "at"
            | "to"
            | "of"
            | "by"
            | "is"
            | "it"
            | "as"
            | "or"
            | "be"
            | "we"
            | "us"
            | "if"
            | "do"
            | "no"
            | "so"
            | "up"
            | "and"
            | "for"
            | "with"
            | "from"
            | "into"
            | "that"
            | "this"
            | "how"
            | "why"
            | "what"
            | "does"
            | "work"
            | "between"
            | "are"
            | "was"
            | "were"
    )
}

const CONCEPT_ANCHORS: &[(&[&str], &str)] = &[
    // UI, Frontend & Canvas
    (&["ui", "hud", "gui", "frontend", "view", "интерфейс", "меню", "экран", "фронт"], "c:ui"),
    (&["modal", "dialog", "popup", "drawer", "модальн", "диалог", "окн", "окон"], "c:modal"),
    (&["canvas", "graph", "render", "zoom", "pan", "physics", "канвас", "граф", "рендер", "отрисов"], "c:canvas"),
    (&["filter", "search", "query", "recall", "lookup", "фильтр", "поиск", "запрос"], "c:search"),
    (&["svelte", "react", "vue", "tailwind", "css", "theme", "style", "компонент", "стил", "тем"], "c:frontend"),
    (&["button", "form", "input", "click", "select", "кнопк", "форм", "ввод", "выдел"], "c:controls"),
    // Code, Architecture & Patterns
    (&["architect", "design", "pattern", "structure", "module", "layer", "архитектур", "паттерн", "структур", "модул", "сло"], "c:architecture"),
    (&["local", "локальн", "переменн", "register", "регистр"], "c:localvar"),
    (&["script", "luau", "lua", "rust", "typescript", "python", "скрипт", "код"], "c:script"),
    (&["config", "settings", "manifest", "env", "toml", "json", "конфиг", "настройк", "манифест"], "c:config"),
    (&["limit", "cap", "max", "quota", "threshold", "огранич", "лимит", "порог", "потолок", "квот"], "c:limit"),
    (&["async", "await", "thread", "worker", "queue", "channel", "асинх", "поток", "воркер", "очеред"], "c:concurrency"),
    (&["build", "compile", "bundle", "release", "ci", "deploy", "сборк", "компил", "релиз", "депло"], "c:build"),
    (&["scan", "scanner", "passport", "overview", "index", "скан", "паспорт", "обзор", "структур"], "c:scan"),
    // Databases & Storage
    (&["datastore", "database", "sqlite", "postgres", "mysql", "sql", "fts", "vec", "баз", "субд", "сохран", "профил"], "c:database"),
    (&["migrat", "schema", "table", "column", "alter", "ddl", "миграц", "схем", "таблиц", "колонк"], "c:schema"),
    (&["snapshot", "backup", "restore", "rollback", "vacuum", "undo", "снапшот", "снимок", "бэкап", "откат", "восстанов"], "c:snapshot"),
    (&["transaction", "wal", "lock", "busy", "mutex", "транзакц", "блокиров", "конкурент"], "c:tx"),
    // Networking, APIs & IPC
    (&["server", "backend", "daemon", "сервер", "бэкенд"], "c:server"),
    (&["client", "browser", "webview", "клиент", "браузер"], "c:client"),
    (&["remote", "network", "rpc", "jsonrpc", "http", "rest", "graphql", "grpc", "websocket", "сеть", "сетев", "апи", "запрос"], "c:network"),
    (&["ipc", "pipe", "socket", "mcp", "stdio", "bridge", "канал", "пайп", "сокет", "мост"], "c:ipc"),
    // Auth, Security & Reliability
    (&["protect", "guard", "security", "auth", "oauth", "jwt", "session", "rbac", "anti", "защит", "безопас", "авториз", "аутент", "сесс", "накрут", "проверк"], "c:security"),
    (&["secret", "token", "key", "encrypt", "hash", "csp", "xss", "csrf", "секрет", "токен", "ключ", "шифр", "хэш", "уязвим"], "c:secrets"),
    (&["fix", "bug", "error", "crash", "panic", "broken", "исправ", "ошибк", "баг", "почин", "краш", "сбо", "паден"], "c:bugfix"),
    (&["test", "spec", "assert", "mock", "eval", "verify", "check", "тест", "проверк", "валид", "регресс"], "c:testing"),
    (&["timeout", "cooldown", "delay", "interval", "retry", "backoff", "таймаут", "кулдаун", "задерж", "интервал", "повтор"], "c:timing"),
    (&["contradict", "conflict", "revision", "supersede", "stale", "outdated", "противореч", "конфликт", "ревиз", "устарел", "свежест"], "c:conflict"),
    // Performance, Memory & Plasticity
    (&["cache", "lru", "memory", "ram", "ebbinghaus", "retention", "кэш", "памят", "озу", "удержан", "забыван"], "c:memory"),
    (&["perf", "latency", "speed", "optimiz", "debounce", "throttle", "batch", "производ", "скорост", "оптимиз", "пакетн"], "c:perf"),
    (&["sleep", "consolidat", "archive", "prune", "dedup", "сон", "консолид", "архив", "сжат", "дедуп"], "c:sleep"),
    // Product, Monetization & Templates
    (&["monetiz", "robux", "donat", "gamepass", "stripe", "billing", "plan", "pro", "team", "монетиз", "донат", "подписк", "тариф"], "c:monetize"),
    (&["shop", "store", "buy", "purchas", "магазин", "лавк", "покуп"], "c:shop"),
    (&["receipt", "dedup", "processreceipt", "idempoten", "чек", "идемпотент"], "c:receipt"),
    (&["template", "preset", "cartridge", "obsidian", "markdown", "шаблон", "картридж", "заметк"], "c:template"),
    // GameDev / Simulation Domain (kept intact for GameDev cartridges)
    (&["teleport", "warp", "portal", "snap", "телепорт", "перенос", "портал"], "c:teleport"),
    (&["world", "island", "zone", "biome", "мир", "остров", "зон", "локац"], "c:world"),
    (&["player", "character", "hum", "игрок", "персонаж"], "c:player"),
    (&["crystal", "ore", "node", "gem", "shard", "кристалл", "руд", "оскол"], "c:crystal"),
    (&["storm", "meteor", "event", "шторм", "метеор", "ивент", "событ"], "c:event"),
    (&["combo", "streak", "mult", "multiplier", "комбо", "сери", "множител"], "c:combo"),
    (&["gold", "golden", "золот"], "c:gold"),
    (&["pet", "pets", "egg", "hatch", "питом", "яйц", "вылуп"], "c:pet"),
    (&["boss", "raid", "coop", "co-op", "trial", "босс", "рейд", "кооп", "испытан"], "c:boss"),
    (&["dash", "dodge", "iframe", "рывок", "уклон"], "c:dodge"),
    (&["rebirth", "prestige", "возрожд", "вознесен", "престиж"], "c:rebirth"),
];

fn project_feature(vec: &mut [f32], bytes: &[u8], weight: f32) {
    let hash = fnv1a_64(bytes);
    let idx = (hash as usize) % vec.len();
    let sign = if ((hash >> 32) & 1) == 0 { 1.0 } else { -1.0 };
    if let Some(slot) = vec.get_mut(idx) {
        *slot += sign * weight;
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn l2_normalize(vec: &mut [f32]) {
    let norm_sq: f32 = vec.iter().map(|v| v * v).sum();
    let norm = norm_sq.sqrt();
    if norm > 1e-8 {
        for v in vec.iter_mut() {
            *v /= norm;
        }
    }
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0_f32;
    let mut na = 0.0_f32;
    let mut nb = 0.0_f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= 1e-8 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0)
    }
}

pub fn f32_slice_to_le_bytes(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * std::mem::size_of::<f32>());
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn le_bytes_to_f32_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}
