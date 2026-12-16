# CortexGraph — Архитектура системы

## 1. Философия и цели
**CortexGraph** — локальный «внешний мозг» для ИИ-агентов (**Claude Desktop**, **Claude Code**, **Cursor**, **VS Code (MCP)** и **Antigravity**).

Ключевые принципы:
- **Сверхлегкий десктопный клиент (~15–25 МБ)** без тяжелых серверных или контейнерных зависимостей (без Docker, сторонних БД и Electron).
- **100% локальная работа и экономия токенов**: векторный/лексический поиск, сканирование структуры проекта, проверка свежести файлов, детекция противоречий и консолидация памяти происходят локально на CPU без вызовов облачных LLM-API.
- **Надёжность и обратимость**: режим SQLite `WAL` + `busy_timeout = 8000`, ретраи конкурентных транзакций, атомарная запись конфигов и автоматические снимки `.brain` перед каждой «Фазой сна».

---

## 2. Технологический стек
| Слой | Технологии | Назначение |
| :--- | :--- | :--- |
| **Desktop Shell** | Tauri v2 (Rust) | Нативное окно (`1360×840`, фон `#06080d`), 35 Tauri-команд, замер RSS/Working Set RAM процесса через API ОС, IPC-сервер, управление снимками и событиями |
| **Frontend UI** | Svelte 5 (Runes) + TypeScript + Tailwind CSS v4 | Интерактивный Canvas-граф со «спящей физикой», быстрыми фильтрами, мультивыбором и массовыми действиями, модалка «Здоровье мозга» и откат снимков, инспектор с debounce-сохранением и привязкой к файлам, `Ctrl+K` палитра |
| **Хранилище (`.brain`)** | SQLite + `sqlite-vec` + `FTS5` | Единый переносимый файл памяти в режиме `WAL` с графом синапсов, векторным индексом, полнотекстовым поиском, привязкой к файлам и историей ревизий |
| **Эмбеддинги и сканер** | Локальный CPU `LocalEmbedder` (384-dim) + `scanner.rs` | Оффлайн-векторизация с расширенным RU/EN словарём концептов, сплиттером `CamelCase`/`snake_case` и сканером структуры проекта без шума |
| **Agent Integration** | Встроенный MCP JSON-RPC 2.0 сервер (`--mcp-stdio`, 11 инструментов) + Local IPC | Headless-интеграция с IDE/CLI-агентами, «паспорт проекта за 30 секунд», проверка свежести файлов и live-синхронизация с GUI |

---

## 3. Структура репозитория
```text
cortexgraph/
├── .antigravity/
│   └── rules.md                      # Системные правила и ограничения проекта для ИИ-агентов
├── .github/workflows/ci.yml          # CI-пайплайн (Svelte check/build + Rust check/test)
├── docs/
│   ├── ARCHITECTURE.md               # Архитектурная документация
│   └── SCALE_AND_MONETIZATION.md     # Продуктовая стратегия, до/после и модель Free/Pro/Team
├── src/                              # Фронтенд (Svelte 5 + TypeScript + Tailwind CSS v4)
│   ├── lib/
│   │   ├── components/
│   │   │   ├── BrainHealthModal.svelte # Модалка «Здоровье мозга», свежесть файлов и снимки/откат
│   │   │   ├── CartridgeModal.svelte   # Профили .brain, шаблоны сценариев, скан проекта, Obsidian
│   │   │   ├── CommandPalette.svelte   # Ctrl+K поиск, команды, скан, снимки и картриджи
│   │   │   ├── McpModal.svelte         # Авто-установщик MCP-конфига и проверка статуса клиентов
│   │   │   ├── NeuralCanvas.svelte     # Силовой граф, быстрые фильтры, мультивыбор и Трасса Recall
│   │   │   ├── NodeInspector.svelte    # Read/Edit с debounce, 2-step delete, file_path и ревизии
│   │   │   ├── OnboardingModal.svelte  # Интерактивный 4-шаговый гид для новичков
│   │   │   ├── RoiHud.svelte           # HUD RAM, экономии токенов, здоровья мозга и «Фазы сна»
│   │   │   └── ThoughtBar.svelte       # Recall (с рабочим фокусом/тегами) и создание нейронов
│   │   ├── stores/
│   │   │   └── brainStore.svelte.ts    # Svelte 5 Runes стор + Tauri IPC/event listeners
│   │   ├── types/
│   │   │   └── graph.ts                # Строгие TypeScript-контракты
│   │   └── utils/
│   │       └── markdown.ts             # Безопасный рендер Markdown, #тегов и [[wikilinks]]
│   └── App.svelte
└── src-tauri/                        # Бэкенд (Rust + Tauri v2)
    ├── Cargo.toml
    ├── tauri.conf.json
    └── src/
        ├── main.rs                   # Роутер запуска: `--mcp-stdio` или Tauri GUI
        ├── lib.rs                    # AppState, 35 Tauri-команд, IPC/WAL и тесты
        ├── db/
        │   ├── mod.rs                # BrainDatabase: SQLite, миграции, retry-транзакции, VACUUM INTO
        │   ├── schema.rs             # DDL: nodes (+ grounding-колонки), edges, meta, node_revisions, fts_nodes, vec_nodes
        │   ├── queries.rs            # RRF-поиск с focus, проверка свежести файлов, bulk-операции, детектор конфликтов
        │   ├── snapshots.rs          # Снимки .brain, авто-ротация и транзакционный откат
        │   ├── templates.rs          # Готовые стартовые шаблоны (Roblox, Web/SaaS, AI, PKM)
        │   ├── importer.rs           # Односторонний импорт Obsidian Vault (.md)
        │   └── cartridges.rs         # Реестр профилей `cartridges.json` и привязка папок проектов
        ├── brain/
        │   ├── embedder.rs           # 384-мерный локальный эмбеддер с RU+EN словарём концептов
        │   ├── plasticity.rs         # Кривая забывания Эббингауза и хеббовское обновление синапсов
        │   ├── scanner.rs            # Авто-сканер структуры проекта и генератор паспорта
        │   └── sleep.rs              # «Фаза сна»: авто-снимок, дедупликация, защита ревизий, перенос рёбер
        └── mcp/
            ├── server.rs             # JSON-RPC 2.0 MCP-сервер (11 инструментов)
            ├── ipc.rs                # Мост Named Pipe / Unix Socket + 250 мс WAL fallback-монитор
            └── installer.rs          # Безопасное JSON-слияние конфигов для 5 поддерживаемых клиентов
```

---

## 4. Схема базы данных `.brain` (SQLite)

Файл `.brain` — стандартная база SQLite (`PRAGMA journal_mode = WAL`, `PRAGMA busy_timeout = 8000`, `PRAGMA foreign_keys = ON`, `PRAGMA synchronous = NORMAL`) с обратной совместимостью через автоматическую миграцию колонок (`migrate_nodes_metadata_columns`) и `edges`-ограничения:

1. **`nodes`** — нейроны (единицы долговременной памяти):
   - `id TEXT PRIMARY KEY` (`core-*` / `sem-*` / `epi-*` / `arch-*` / `node-<8 hex>`)
   - `title TEXT NOT NULL`, `content TEXT NOT NULL`
   - `node_type TEXT NOT NULL CHECK(node_type IN ('core', 'semantic', 'episodic', 'archive'))`
   - `pinned INTEGER NOT NULL DEFAULT 0` (иммунитет к затуханию)
   - `strength REAL NOT NULL DEFAULT 1.0`, `retention REAL NOT NULL DEFAULT 1.0`
   - `access_count INTEGER NOT NULL DEFAULT 1`, `token_estimate INTEGER NOT NULL DEFAULT 0`
   - `created_at INTEGER NOT NULL`, `last_accessed_at INTEGER NOT NULL`, `updated_at INTEGER NOT NULL`
   - `file_path TEXT` — относительный или абсолютный путь привязанного файла проекта
   - `file_hash TEXT` — детерминированный 128-битный хэш содержимого файла для детекции устаревания
   - `source_kind TEXT NOT NULL DEFAULT 'manual'` (`manual` / `mcp` / `scan` / `obsidian` / `template`)
   - `confidence REAL NOT NULL DEFAULT 1.0` — достоверность узла ($0.05 \dots 1.0$)
   - `tags TEXT NOT NULL DEFAULT ''` — нормализованные теги задачи/фокуса

2. **`edges`** — направленные синапсы между нейронами:
   - `source_id TEXT NOT NULL`, `target_id TEXT NOT NULL`
   - `relation TEXT NOT NULL CHECK(relation IN ('relates_to', 'part_of', 'depends_on', 'fixes', 'contradicts', 'derived_from'))`
   - `weight REAL NOT NULL DEFAULT 0.5`, `fire_count INTEGER NOT NULL DEFAULT 1`, `last_fired_at INTEGER NOT NULL`

3. **`node_revisions`** — неизменяемый журнал противоречий и уточнений знаний.
4. **`meta`** — служебные счётчики ROI (`tokens_saved`, `recalls_count`).
5. **`fts_nodes`** (`FTS5`) — лексический BM25-поиск с весами колонок (`title` 2.5, `content` 1.0).
6. **`vec_nodes`** (`sqlite-vec` `vec0`) — плотные векторы `embedding float[384]`.

---

## 5. Гибридный поиск (RRF), сканер проекта, свежесть и «Фаза сна»

### Гибридный поиск (`hybrid_recall_with_options`)
1. **Vector KNN (`vec_nodes`)** — косинусная близость 384-мерных эмбеддингов (обогащённых RU+EN концептами: архитектура, БД, сеть/API, UI, тестирование, безопасность, производительность, GameDev).
2. **Lexical BM25 (`fts_nodes`)** — `bm25(fts_nodes, 0.0, 2.5, 1.0)`.
3. **Reciprocal Rank Fusion (RRF)** с $k = 60$, word-boundary лексическими бонусами, бустом рабочего фокуса/тегов (`focus_tags`), понижением устаревших по `contradicts` узлов (`* 0.80`) и масштабированием по удержанности `0.4 + 0.6 * retention`.
4. **Graph Spreading Activation (`edges`)** — обход на 1–2 хопа по рёбрам с весом `>= 0.25` (множители `0.45` на 1-м хопе и `0.18` на 2-м хопе с демпфированием хабов).
5. **Freshness Grounding** — если у найденного нейрона есть `file_path`, проверяется актуальность файла на диске (`stale` / `missing`), и агент получает `potentiallyStale: true`.

### Снимки и «Фаза сна» (`snapshots.rs`, `sleep.rs`)
- Перед запуском `sleep::run_consolidation` (для файловых `.brain`) автоматически создаётся снимок `<timestamp>__auto-sleep__<id>.brain` через `VACUUM INTO` (до 15 снимков на картридж).
- Во сне: узлы с ребром `contradicts` защищены от авто-слияния; перед удалением дубликата ссылки в `node_revisions` переносятся на выживший узел; рёбра затухают только после 24-часового cooldown.
- При восстановлении (`restore_snapshot_from_path`) сначала создаётся страховочный снимок `pre-restore`, затем состояние атомарно восстанавливается в активную БД.

---

## 6. MCP-сервер (11 инструментов) и Tauri-команды

### Встроенный MCP-сервер (`mcp/server.rs`)
- `memory_project_overview(focus?, maxTokens?)` — компактный паспорт проекта (правила ядра, противоречия, изменённые файлы, ключевой контекст).
- `memory_project_scan(projectPath?, commitToBrain?)` — сканер кодовой базы и запись паспорта/зон.
- `memory_recall(query, limit?, minRetention?, focus?)` — гибридный RRF-поиск с проверкой свежести файлов.
- `memory_commit(title, content, nodeType?, pinned?, linkToId?, relation?, filePath?, tags?, confidence?)`
- `memory_update(nodeId, title?, content?, nodeType?, pinned?, reason?, filePath?, tags?)`
- `memory_delete(nodeId? | sourceId, targetId, relation?)`
- `memory_reinforce(nodeIds, boost?)`
- `memory_sleep()`
- `memory_revisions(nodeId?, limit?)`
- `memory_status(nodeId?, limit?)`
- `memory_cartridge(action?, name?, path?, seedStarter?, template?, projectPath?)`

### Tauri-команды (`src-tauri/src/lib.rs`)
- **Граф, ревизии и массовые операции**: `get_graph_snapshot`, `get_node_revisions`, `commit_memory_node`, `update_memory_node`, `delete_memory_node`, `bulk_update_memory_nodes`, `bulk_delete_memory_nodes`, `link_memory_nodes`, `unlink_memory_nodes`
- **Память, здоровье и сканер**: `recall_memory`, `reinforce_memory`, `simulate_forgetting`, `run_sleep_consolidation`, `get_brain_health`, `verify_node_file`, `scan_project_structure`
- **Снимки и откат**: `create_brain_snapshot`, `list_brain_snapshots`, `restore_brain_snapshot`
- **MCP и авто-установка**: `mcp_jsonrpc_request`, `get_mcp_install_status`, `install_mcp_client`, `uninstall_mcp_client`, `install_all_mcp_clients`
- **Картриджи `.brain`, шаблоны и импорт**: `export_brain_cartridge`, `import_brain_cartridge`, `list_brain_cartridges`, `list_cartridge_templates`, `create_brain_cartridge`, `switch_brain_cartridge`, `bind_cartridge_project`, `reset_active_brain`, `import_obsidian_vault`, `get_ui_preferences`, `set_onboarding_completed`
