# CortexGraph — Архитектура системы

## 1. Философия и цели
**CortexGraph** — локальная долговременная ассоциативная память («второй мозг») для ИИ-агентов (**Claude Desktop**, **Claude Code**, **Cursor**, **VS Code (MCP)** и **Antigravity**).

Ключевые принципы:
- **Сверхлегкий десктопный клиент (~11–25 МБ)** без тяжелых серверных или контейнерных зависимостей (без Docker, сторонних БД и Electron).
- **100% локальная работа и экономия токенов**: векторный/лексический поиск, детекция противоречий и консолидация памяти происходят локально на CPU без вызовов облачных LLM-API.
- **Прозрачность в реальном времени**: визуализация графа знаний, импульсов активации синапсов, отладчика `Recall trace`, кривой забывания и сэкономленных токенов.

---

## 2. Технологический стек
| Слой | Технологии | Назначение |
| :--- | :--- | :--- |
| **Desktop Shell** | Tauri v2 (Rust) | Нативное окно (`1360×840`, фон `#06080d`), 24 Tauri-команды, честный замер RSS/Working Set RAM процесса через API ОС, IPC-сервер, управление жизненным циклом и событиями |
| **Frontend UI** | Svelte 5 (Runes) + TypeScript + Tailwind CSS v4 | Интерактивный Canvas-граф с zoom/pan и «спящей физикой», инспектор нейронов с режимами `Read / Edit` и кликабельными `[[ссылками]]`, командная палитра `Ctrl+K`, ROI HUD, модалки картриджей (вкл. импорт Obsidian) и MCP |
| **Хранилище (`.brain`)** | SQLite + `sqlite-vec` + `FTS5` | Единый переносимый файл памяти в режиме `WAL` с графом синапсов, векторным индексом, полнотекстовым поиском и историей ревизий |
| **Эмбеддинги** | Локальный CPU `LocalEmbedder` (384-dim feature hashing) | Оффлайн-векторизация текста (словесные токены + символьные 3-граммы с FNV-1a проекцией и L2-нормализацией) без загрузки внешних весов |
| **Agent Integration** | Встроенный MCP JSON-RPC 2.0 сервер (`--mcp-stdio`) + Local IPC | Headless-интеграция с IDE/CLI-агентами и синхронизация в реальном времени с открытым GUI через Named Pipe / Unix Socket и WAL-монитор |

---

## 3. Структура репозитория
```text
cortexgraph/
├── .antigravity/
│   └── rules.md                      # Системные правила и ограничения проекта для ИИ-агентов
├── .github/
│   └── workflows/
│       └── ci.yml                    # CI-пайплайн (Svelte check/build + Rust check/test)
├── docs/
│   └── ARCHITECTURE.md               # Архитектурная документация
├── src/                              # Фронтенд (Svelte 5 + TypeScript + Tailwind CSS v4)
│   ├── lib/
│   │   ├── components/
│   │   │   ├── CommandPalette.svelte # Командная палитра (Ctrl+K) для поиска и команд
│   │   │   ├── NeuralCanvas.svelte   # Силовой граф с zoom/pan, спящей физикой и Recall trace
│   │   │   ├── NodeInspector.svelte  # Read/Edit Markdown-инспектор, [[ссылки]], синапсы и node_revisions
│   │   │   ├── ThoughtBar.svelte     # Поиск ассоциаций и быстрое создание нейронов
│   │   │   ├── RoiHud.svelte         # HUD реальной RAM, экономии токенов, Ctrl+K, «Фаза сна»
│   │   │   ├── CartridgeModal.svelte # Профили .brain, односторонний импорт Obsidian (.md), VACUUM INTO
│   │   │   └── McpModal.svelte       # Авто-установщик MCP-конфига и копирование JSON-сниппетов
│   │   ├── stores/
│   │   │   └── brainStore.svelte.ts  # Svelte 5 Runes стор, вызовы Tauri invoke и подписки на события
│   │   ├── types/
│   │   │   └── graph.ts              # Строгие TypeScript-контракты узлов, синапсов, ревизий и картриджей
│   │   └── utils/
│   │       └── markdown.ts           # Безопасный рендер Markdown, #тегов и кликабельных [[wikilinks]]
│   ├── app.css                       # Подключение Tailwind CSS v4 и темной палитры
│   ├── main.ts                       # Точка входа фронтенда
│   └── App.svelte                    # Корневая компоновка интерфейса + глобальный Ctrl+K
└── src-tauri/                        # Бэкенд (Rust + Tauri v2)
    ├── Cargo.toml
    ├── tauri.conf.json
    └── src/
        ├── main.rs                   # Роутер запуска: `--mcp-stdio` или Tauri GUI
        ├── lib.rs                    # AppState, 24 Tauri-команды, запуск IPC/WAL и интеграционные тесты
        ├── db/
        │   ├── mod.rs                # BrainDatabase: инициализация SQLite + sqlite-vec, reset, VACUUM INTO
        │   ├── schema.rs             # DDL: nodes, edges, meta, node_revisions, fts_nodes, vec_nodes
        │   ├── queries.rs            # RRF-поиск, CRUD, замер RSS/Working Set RAM, детектор противоречий
        │   ├── importer.rs           # Односторонний импорт Obsidian Vault (.md, YAML, #теги, [[wikilinks]])
        │   └── cartridges.rs         # Реестр профилей `cartridges.json` и метаданные картриджей
        ├── brain/
        │   ├── mod.rs
        │   ├── embedder.rs           # Локальный 384-мерный feature-hash эмбеддер на CPU
        │   ├── plasticity.rs         # Кривая забывания Эббингауза и хеббовское обновление синапсов
        │   └── sleep.rs              # «Фаза сна»: дедупликация, перенос синапсов, cooldown-защита рёбер
        └── mcp/
            ├── mod.rs
            ├── server.rs             # JSON-RPC 2.0 MCP-сервер (9 инструментов)
            ├── ipc.rs                # Мост Named Pipe / Unix Socket + 250 мс WAL fallback-монитор
            └── installer.rs          # Безопасное JSON-слияние конфигов для 5 поддерживаемых клиентов
```

---

## 4. Схема базы данных `.brain` (SQLite)

Файл `.brain` — стандартная база SQLite (`PRAGMA journal_mode = WAL`, `PRAGMA busy_timeout = 5000`, `PRAGMA foreign_keys = ON`, `PRAGMA synchronous = NORMAL`) со следующими таблицами:

1. **`nodes`** — нейроны (единицы долговременной памяти):
   - `id TEXT PRIMARY KEY` (`core-*` / `sem-*` / `epi-*` / `arch-*` / `node-<8 hex>`)
   - `title TEXT NOT NULL`, `content TEXT NOT NULL`
   - `node_type TEXT NOT NULL CHECK(node_type IN ('core', 'semantic', 'episodic', 'archive'))`
   - `pinned INTEGER NOT NULL DEFAULT 0` (иммунитет к затуханию)
   - `strength REAL NOT NULL DEFAULT 1.0` (стабильность памяти $S$)
   - `retention REAL NOT NULL DEFAULT 1.0` (текущая удержанность $R \in [0.05, 1.0]$)
   - `access_count INTEGER NOT NULL DEFAULT 1`
   - `token_estimate INTEGER NOT NULL DEFAULT 0`
   - `created_at INTEGER NOT NULL`, `last_accessed_at INTEGER NOT NULL`, `updated_at INTEGER NOT NULL`

2. **`edges`** — направленные синапсы между нейронами:
   - `source_id TEXT NOT NULL`, `target_id TEXT NOT NULL`
   - `relation TEXT NOT NULL CHECK(relation IN ('relates_to', 'depends_on', 'contradicts', 'derived_from'))`
   - `weight REAL NOT NULL DEFAULT 0.5` ($w \in (0, 1]$)
   - `fire_count INTEGER NOT NULL DEFAULT 1`, `last_fired_at INTEGER NOT NULL`
   - `PRIMARY KEY (source_id, target_id, relation)` с `ON DELETE CASCADE`

3. **`node_revisions`** — неизменяемый журнал противоречий и уточнений знаний:
   - `id TEXT PRIMARY KEY` (`rev-<8 hex>`)
   - `node_id TEXT NOT NULL` (исходный узел), `superseded_by_id TEXT NOT NULL` (новый конфликтующий узел)
   - `reason TEXT NOT NULL`, `previous_title TEXT NOT NULL`, `previous_content TEXT NOT NULL`, `created_at INTEGER NOT NULL`
   - Индекс `idx_revisions_node` по `node_id`

4. **`meta`** — служебные счетчики ROI (`tokens_saved`, `recalls_count`).

5. **`fts_nodes`** (`FTS5` виртуальная таблица) — лексический BM25-поиск по `title` и `content` (синхронизируется триггерами `nodes_ai`, `nodes_ad`, `nodes_au`).

6. **`vec_nodes`** (`sqlite-vec` `vec0` виртуальная таблица) — плотные векторы `embedding float[384]`.

---

## 5. Гибридный поиск (RRF), детектор противоречий и нейропластичность

### Гибридный поиск (`hybrid_recall`)
Объединяет три сигнала с последующим ранжированием:
1. **Vector KNN (`vec_nodes`)** — косинусная близость 384-мерных эмбеддингов.
2. **Lexical BM25 (`fts_nodes`)** — точное совпадение терминов/идентификаторов.
3. **Reciprocal Rank Fusion (RRF)** с $k = 60$, лексическим бонусом за вхождение в `title`/`content` и масштабированием по удержанности `0.4 + 0.6 * retention`.
4. **Graph Spreading Activation (`edges`)** — распространение активации на 1–2 хопа от топ-кандидатов по ребрам с весом `>= 0.25` (множители `0.55` на 1-м хопе и `0.25` на 2-м хопе).

### Детектор противоречий (`detect_conflict`)
При вызове `commit_node` новый узел не перезаписывает старые знания:
- Проверяются ближайшие по вектору и лексическому пересечению (`>= 0.28`) неархивные узлы на маркеры замены/устаревания, конфликтующие технологические/статусные пары и смену числовых параметров/портов (`similarity >= 0.42`).
- При обнаружении конфликта создается ребро `contradicts` (`weight = 0.85`), возвращаются структурированные `contradictionFlags` и `potentialContradictions`, а исходное состояние сохраняется в `node_revisions`.

### Кривая забывания Эббингауза и «Фаза сна»
- **Затухание (`plasticity.rs`)**: для незакрепленных узлов $R(\Delta t) = W_0 \cdot \exp(-\lambda \cdot \Delta t)$, где $\lambda = 1 / \max(S, 1.0)$, результат ограничивается диапазоном `[0.05, 1.0]`.
- **Подкрепление (`reinforce_nodes`)**: повышает `strength` (до `30.0`), сбрасывает `retention = 1.0`, разархивирует узел в `semantic` и усиливает смежные синапсы (правило Хебба: `+0.12` между двумя активированными узлами, `+0.06` для одного).
- **«Фаза сна» (`sleep::run_consolidation`)**:
  1. Находит семантические дубликаты среди не-`core`/не-`pinned`/не-`archive` узлов (косинусное сходство `>= 0.90` или совпадение заголовка), сливает контекст на узел с большей `strength`.
  2. Переносит и усредняет входящие/исходящие синапсы на выживший узел (`relinked_edges`).
  3. Переводит узлы с `retention < 0.25` в `archive`.
  4. Ослабляет только старые не-`contradicts` ребра (`* 0.94`, если `now - last_fired_at >= 24 ч`) и удаляет устаревшие (`< 0.12`), не трогая недавно активированные синапсы и связи `contradicts`.

---

## 6. Картриджи `.brain`, MCP-сервер, IPC-мост и команды Tauri

### Синхронизация профилей (`cartridges.rs`)
Реестр `cartridges.json` в каталоге данных приложения (`%APPDATA%\dev.cortexgraph.app` на Windows или `~/.local/share/dev.cortexgraph.app` на Unix) хранит `activePath` и до 12 `recentPaths`.
- В GUI доступны создание чистых или стартовых картриджей, переключение профилей на лету, полный/стартовый сброс (`reset_active_brain`) и экспорт/импорт через `VACUUM INTO`.
- При запуске в режиме `--mcp-stdio` функция `default_brain_path_for_cli()` читает `cartridges.json` и подключается к активному `.brain` (если файл существует), либо к `default.brain`.

### Встроенный MCP-сервер (`mcp/server.rs`)
Поддерживает JSON-RPC 2.0 методы `initialize`, `ping`, `tools/list`, `tools/call` и уведомления (например, `notifications/initialized`) с 9 инструментами:
- **`memory_recall(query, limit?, minRetention?)`** — гибридный RRF-поиск; возвращает компактные совпадения и `estimatedTokensSaved`, а также отправляет `SynapsePulse`.
- **`memory_commit(title, content, nodeType?, pinned?, linkToId?, relation?)`** — коммит нейрона в активный `.brain`, авто-связывание, детектор противоречий и запись `node_revisions`.
- **`memory_update(nodeId, title?, content?, nodeType?, pinned?, reason?)`** — обновление узла с сохранением предыдущей версии в `node_revisions`.
- **`memory_delete(nodeId? | sourceId, targetId, relation?)`** — удаление узла по ID или синапса между парой узлов.
- **`memory_reinforce(nodeIds, boost?)`** — укрепление узлов и связанных синапсов.
- **`memory_sleep()`** — запуск консолидации «Фаза сна» из агента.
- **`memory_revisions(nodeId?, limit?)`** — чтение истории изменений и конфликтов из `node_revisions`.
- **`memory_status(nodeId?, limit?)`** — статистика активного картриджа, реальные счётчики экономии и инспекция отдельного узла.
- **`memory_cartridge(action?, name?, path?, seedStarter?, projectPath?)`** — список картриджей `.brain`, переключение и создание нового изолированного мозга.

### Живой IPC-мост (`mcp/ipc.rs`)
Дочерние процессы `--mcp-stdio` отправляют JSON-сообщения `IpcEventMessage` (`SynapsePulse` / `NodeCommitted`) по Named Pipe (`\\.\pipe\cortexgraph-ipc` на Windows) или Unix Socket (`/tmp/cortexgraph-ipc.sock`).
- В GUI работает `spawn_ipc_listener`, транслирующий события в Tauri (`synapse_pulse`, `brain://node-committed`, `brain://contradiction-detected`, `brain://graph-synced`).
- Резервный `spawn_wal_monitor` каждые **250 мс** проверяет `PRAGMA data_version`, количество узлов/обращений и временные метки, синхронизируя интерфейс при любых внешних изменениях `.brain`.

### Авто-установщик MCP (`mcp/installer.rs`)
Безопасно объединяет запись `cortexgraph --mcp-stdio` в существующие JSON-конфиги без перезаписи других серверов для 5 клиентов: **Claude Desktop** (`claude_desktop`), **Claude Code** (`claude_code`), **Cursor** (`cursor`), **VS Code (MCP)** (`vscode`) и **Antigravity** (`antigravity`).

### Tauri-команды (`src-tauri/src/lib.rs`)
- **Граф и ревизии**: `get_graph_snapshot`, `get_node_revisions`, `commit_memory_node`, `update_memory_node`, `delete_memory_node`, `link_memory_nodes`, `unlink_memory_nodes`
- **Память и пластичность**: `recall_memory`, `reinforce_memory`, `simulate_forgetting`, `run_sleep_consolidation`
- **MCP и авто-установка**: `mcp_jsonrpc_request`, `get_mcp_install_status`, `install_mcp_client`, `uninstall_mcp_client`, `install_all_mcp_clients`
- **Картриджи `.brain` и импорт**: `export_brain_cartridge`, `import_brain_cartridge`, `list_brain_cartridges`, `create_brain_cartridge`, `switch_brain_cartridge`, `bind_cartridge_project`, `reset_active_brain`, `import_obsidian_vault`
