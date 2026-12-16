# Полевой отчёт CortexGraph на реальном Roblox/Luau-проекте (`AetherForge`)

> **Дата тестирования:** 2026-12-16  
> **Сборка CortexGraph:** `d:\CortexGraph\src-tauri\target\release\cortexgraph.exe` (`v0.1.0`, MCP protocol `2024-11-05`)  
> **Тестируемый проект:** `D:\AetherForge` (Roblox Luau, `PlaceId: 112004629643802`, milestone `Stage 9.41`, 43 `.luau`/`.lua` скрипта, 2 `.rbxl`/`.rbxlx` референса)  
> **Картридж теста:** `C:\Users\Varork\AppData\Roaming\dev.cortexgraph.app\cartridges\roblox-field-test.brain` (привязан к `D:\AetherForge`; активный профиль возвращён на `default.brain`)

---

## 1. Резюме полевого теста

**Вердикт:** Движок CortexGraph уверенно работает как локальный `SQLite + sqlite-vec + FTS5` граф памяти с минимальными задержками (**16.8–22.7 мс** на полный цикл вызова `--mcp-stdio`, включая запуск процесса, инференс эмбеддингов, поиск, обновление метаданных и отправку события в открытое окно UI по Named Pipe `\\.\pipe\cortexgraph-ipc`). На точных технических и идентификаторных запросах (`SecurityGuard`, `PivotTo`, `ProcessReceipt`, `DataManager`) память дала **100% попадание (5/5 ожидаемых нейронов)** при сокращении объёма контекста в **21.9x–47.8x** по сравнению с чтением исходных файлов проекта.

В то же время боевая обкатка на смешанном RU/EN-проекте вскрыла **5 конкретных архитектурных проблем** в текущей реализации (v0.1.0):
1. **Ловушка автосидирования пустого картриджа в `--mcp-stdio` (`src-tauri/src/lib.rs:461`):** при открытии пустого `.brain` (0 узлов) через `BrainDatabase::open()` вместо `open_cartridge()` сервер молча засевает 8 стартовых демо-узлов CortexGraph.
2. **Слепота 384-мерного хеш-эмбеддера к русско-английским синонимам и перефразам (`src-tauri/src/brain/embedder.rs`):** на 4 чисто русских/синонимичных запросах без точных Luau-идентификаторов (`Q3`, `Q5`, `Q6`, `Q8`) `memory_recall` показал **0% попадания (0/6)**.
3. **Захват топа выдачи графовыми хабами (`*entry += propagated`, `src-tauri/src/db/queries.rs:1180`):** на запросе `Q7` нужный узел `Endgame Rift Trials...` занял **#1 место в FTS5 (`bm25 = -8.232`)**, но не попал даже в топ-4 ответа, так как плотный кластер `episodic`-узлов взаимно накрутил себе рейтинг за 1–2 шага обхода.
4. **Ложноположительный конфликт чисел (`detect_conflict`, `src-tauri/src/db/queries.rs:1548`):** число `80,000` (цена Rebirth) было разбито по запятой на `80` и `000` и вызвало ложное ребро `contradicts` (`weight = 0.85`) против узла о яйцах питомцев (`950, 30, 120, 10, 50`).
5. **Отсутствие сервисных MCP-инструментов и чувствительность `cartridges.json` к UTF-8 BOM:** через MCP недоступны `sleep_consolidation`, управление картриджами, просмотр `node_revisions` и редактирование/удаление ошибочных узлов.

---

## 2. Проверка MCP-конфигурации, IPC-моста и создания картриджа

### 2.1. Конфиг и транспорт
- В `C:\Users\Varork\.gemini\antigravity\mcp_config.json` активен сервер `cortexgraph` с командой `D:\CortexGraph\src-tauri\target\release\cortexgraph.exe --mcp-stdio`.
- Прямой вызов `--mcp-stdio` (`initialize` -> `notifications/initialized` -> `tools/list`) вернул 3 зарегистрированных инструмента: `memory_recall`, `memory_commit`, `memory_reinforce`.
- Проверена работа GUI-процесса (`cortexgraph.exe`, `CortexGraph — Neural Agent Memory`) и именованного канала Windows `\\.\pipe\cortexgraph-ipc` (`IPC_PIPE_STATUS: CONNECTED_AND_WRITTEN`): каждый `memory_commit`, `memory_recall` и `memory_reinforce` доставлял события `NodeCommitted` / `SynapsePulse` в работающее приложение.

### 2.2. Подтверждённый баг: автосидирование пустого картриджа в `--mcp-stdio`
При создании изолированного пустого картриджа `probe_empty.brain` (`0` узлов) и выполнении одного вызова `memory_recall` через `cortexgraph.exe --mcp-stdio` количество узлов выросло с **0 до 8**:
- В `src-tauri/src/lib.rs:461` функция `run_mcp_stdio()` вызывает `BrainDatabase::open(&brain_path)` (`seed_if_blank = true`), тогда как GUI при переключении использует `BrainDatabase::open_cartridge(&path)` (`seed_if_blank = false`).
- В результате любой чистый проектный картридж без хотя бы одного предварительно записанного узла при первом же обращении MCP-агента загрязняется демо-нейронами (`Отброшенная идея: Docker Qdrant`, `CortexGraph Core`, `Tauri Window #06080d` и др.).
- **Обход при тесте:** `roblox-field-test.brain` был создан пустым (`BrainDatabase::create_cartridge(..., false)`), в него первым записан реальный `core`-узел `Zero-Crash Boot & Isolation Protocol`, после чего все остальные **16 реальных узлов** и тесты выполнялись через `cortexgraph.exe --mcp-stdio`.

### 2.3. Наблюдение по `cartridges.json` и UTF-8 BOM
При парсинге `cartridges.json` в `src-tauri/src/db/cartridges.rs:80` используется `serde_json::from_str(&raw)`. Если файл в Windows был сохранён с UTF-8 BOM (`\xEF\xBB\xBF`, например, стандартным `Set-Content -Encoding UTF8` в PowerShell 5.1), десериализация падает без предупреждения, и `load_registry()` молча перезаписывает реестр дефолтным списком, стирая пользовательские картриджи и `projectBindings`.

---

## 3. Загрузка реальных знаний `D:\AetherForge` и анализ авто-связывания

### 3.1. Масштаб исходного проекта (базовая линия «Без памяти»)
В `D:\AetherForge` ключевые 23 файла (документация `AGENT.md`, `brain/*.md`, конфиги, серверные сервисы и клиентские контроллеры) занимают **1,271,886 символов (~363,396 токенов по формуле `chars / 3.5`)**:

| Слой / ключевые файлы | Размер (символы) | Оценка токенов (`chars / 3.5`) |
| :--- | ---: | ---: |
| Обязательный boot-минимум (`AGENT.md` + `01_CURRENT_STATE.md` + `04_LESSONS_LEARNED.md`) | 59,114 | ~16,891 |
| Остальная документация (`00_GAME_BIBLE`, `02_VISUAL_STANDARDS`, `03_CHANGELOG`, `05_CODE_ARCHITECTURE`) | 97,257 | ~27,789 |
| Конфиги и сеть (`Network`, `CombatConfig`, `PetsConfig`, `EndgameConfig`, `HolidayEventConfig`, `PlayerDataTemplate`) | 103,202 | ~29,487 |
| Серверные модули (`SecurityGuard`, `DataManager`, `CombatAndNodeService`, `PetService`, `EnvironmentService`, `HolidayEventService`, `EndgameRiftService`) | 596,708 | ~170,491 |
| Клиентские контроллеры (`CombatController`, `PetController`, `UIController`) | 415,539 | ~118,727 |
| **Итого (23 ключевых файла)** | **1,271,886** | **~363,396** |

### 3.2. Загруженный граф (17 реальных нейронов: 6 `core`, 6 `semantic`, 5 `episodic`)
После загрузки 17 структурированных узлов граф составил **17 узлов, 46 синапсов, 2,619 токенов** (средняя задержка `memory_commit`: **18.2–22.7 мс**):

- **Что сработало хорошо в `linkedNodes`:**
  - Все 5 `episodic`-узлов с префиксом `Fix ...` корректно получили тип связи `fixes` (`weight = 0.617–0.690`), например `Fix Cross-World lastSafeGroundCF Snap-Back Bug -> Endgame Rift Trials... [fixes w=0.640]` и `Fix UI Modal Lock... -> UI Layout, Luau 200-Local Limit & QA Gate [fixes w=0.667]`.
  - Семантические модули корректно связывались с `core`-архитектурой рёбрами `part_of` и `depends_on` (`DataStore Session Locking -> Zero-Crash Boot [depends_on w=0.665]`, `Monetization -> DataStore Session Locking [relates_to w=0.635]`).
- **Где авто-связывание создало лишние или неточные рёбра:**
  1. **Эффект «супер-хаба» первых узлов:** первый узел `Zero-Crash Boot & Isolation Protocol` набрал **11 связей** (а `3D Craft, Z-Fighting & Albedo Standards` — **9 связей**), поскольку на раннем этапе пул кандидатов мал, и порог допуска слишком мягок (`combined >= 0.14 || vec_sim >= 0.20`).
  2. **Семантически неверные `depends_on`:** узел `DataStore Session Locking & Profile Sanitization` получил `depends_on -> 3D Craft, Z-Fighting & Albedo Standards (w=0.609, sim=0.331)` лишь из-за наличия слова `"using"` в тексте и фоновой близости 3-грамм.
  3. **`episodic -> episodic` как `fixes`:** в `infer_edge_relation` (`queries.rs:1579`) наличие слова `"fix"` даёт тип `fixes` к любому соседу — в итоге `Fix ImportedBossModels...` получил ребро `fixes -> Fix Cross-World lastSafeGroundCF...` (`w=0.620`), хотя один багфикс не исправляет другой багфикс.
  4. **Ложное ребро `contradicts` при первичной загрузке:** при коммите `Pet Eggs, Pity System, Fusion & 120-Form Codex` сработало ложное противоречие против `Rebirth Ladder, RebirthTokens & Persistent Perks` (`similarity = 0.438`, причина: `80, 000 → 950, 30, 120, 10, 50`).

---

## 4. Стресс-тест `memory_recall`, `memory_reinforce` и сравнение «С CortexGraph vs Без памяти»

Проведено **8 реальных запросов** (`limit = 4`, `minRetention = 0.1`) через `cortexgraph.exe --mcp-stdio`:

| ID | Категория и запрос | Ожидаемые узлы | Попадание | Задержка | Возвращено (JSON / токены) | Без памяти (чтение сырых файлов) | Экономия (факт) |
| :--- | :--- | :--- | :---: | ---: | ---: | ---: | ---: |
| **Q1** | **Exact/EN Security:** `SecurityGuard token bucket rate limit reach validation RemoteEvents` | `SecurityGuard`, `Network Registry` | **2/2 (100%)** | 19.2 мс | 3,030 симв. (**~866 ток.**) | `AGENT.md` + `01_CURRENT_STATE` + `SecurityGuard` + `Network` (**~18,954 ток.**) | **21.9x** |
| **Q2** | **Arch Replication:** `How does pet replication work between server and client PivotTo` | `Server-Marker / Client-PivotTo` | **1/1 (100%)** | 19.9 мс | 3,047 симв. (**~871 ток.**) | `AGENT.md` + `05_CODE_ARCH` + `PetService` + `PetController` (**~29,884 ток.**) | **34.3x** |
| **Q3** | **RU Перефраз (баг):** `почему игрока телепортировало обратно на предыдущий остров при смене мира` | `Fix lastSafeGroundCF`, `Endgame/Fall-Recovery` | **0/2 (0%)** | 17.8 мс | 3,015 симв. (**~861 ток.**) | `01_CURRENT_STATE` + `04_LESSONS` + `EnvironmentService` (**~97,717 ток.**) | Промах (нужен `rg` + чтение) |
| **Q4** | **Economy/Receipts:** `RobuxOnly GamePass receipt deduplication ProcessReceipt DataManager` | `Monetization`, `DataStore Session Locking` | **2/2 (100%)** | 18.3 мс | 3,232 симв. (**~923 ток.**) | `01_CURRENT_STATE` + `DataManager` + `CombatConfig` (**~44,080 ток.**) | **47.8x** |
| **Q5** | **RU без терминов:** `ограничение количества локальных переменных в скрипте интерфейса и рамки модальных окон` | `UI Layout 200-Local`, `Fix UI Modal Lock` | **0/2 (0%)** | 18.7 мс | 3,131 симв. (**~895 ток.**) | `AGENT.md` + `04_LESSONS` + `UIController` + `CustomIconBuilder` (**~110,797 ток.**) | Промах (нужен `rg` + чтение) |
| **Q6** | **Синонимы RU/EN:** `кристальный шторм комбо множитель и золотые руды` | `Combat Combos, Crystal Variants` | **0/1 (0%)** | 18.0 мс | 3,090 симв. (**~883 ток.**) | `01_CURRENT_STATE` + `CombatAndNodeService` (**~41,843 ток.**) | Промах (нужен `rg` + чтение) |
| **Q7** | **Co-Op Endgame:** `Co-op boss HP scaling WinterCitadel RiftSanctuary Dash i-frames` | `Endgame Rift Trials`, `SecurityGuard` | **0/2 (0%)** | 18.5 мс | 2,865 симв. (**~819 ток.**) | `01_CURRENT_STATE` + `HolidayEventService` + `EndgameRiftService` + `SecurityGuard` (**~45,264 ток.**) | Промах из-за 2-hop хабов |
| **Q8** | **RU Перефраз (донат):** `монетизация донат магазин защита от накрутки чеков` | `Monetization, Donation Shop` | **0/1 (0%)** | 19.1 мс | 2,854 симв. (**~815 ток.**) | `01_CURRENT_STATE` + `CombatConfig` + `DataManager` (**~44,080 ток.**) | Промах (нужен `rg` + чтение) |

**Сводные цифры по 8 запросам:**
- **Суммарный контекст:** `6,933` токена через `memory_recall` против `432,619` токенов при чтении сырых файлов (разница **62.4x**; и **~21.9x–47.8x** на реально решённых запросах `Q1`, `Q2`, `Q4`). Даже по сравнению с точечным `rg` + чтением окон по 150 строк (~1,500–3,000 токенов на файл + несколько шагов поиска) `memory_recall` укладывается в **1 вызов за ~19 мс (~870 токенов)**.
- **Счётчик `estimatedTokensSaved` в ответе MCP:** возвращает `598–704` токенов — это сумма `tokenEstimate` самих найденных нейронов, а не размер заменённых файлов проекта. Полный JSON-ответ MCP с обёрткой весит на ~200 токенов больше (`815–923` токена).

### 4.1. Почему промахнулись запросы `Q3`, `Q5`, `Q6`, `Q7`, `Q8` (подтверждено диагностикой SQLite/FTS5)
1. **384-мерный хеш-эмбеддер вместо реальной ONNX-модели (`src-tauri/src/brain/embedder.rs`):** хотя в коде и стартовых узлах фигурирует название `ONNX Local Embedder`, фактически используется детерминированный `FNV-1a` хэш слов и символьных 3-грамм. Он не связывает переводные пары и синонимы (`остров` ↔ `World`, `руды` ↔ `Crystal`, `донат` ↔ `Monetization`, `чеков` ↔ `receipt`, `переменных` ↔ `local`).
2. **Двухбуквенные стоп-слова в `build_fts_query` (`queries.rs:1396`):** фильтр `chars().count() >= 2` пропускает предлоги и частицы (`на`, `от`, `Co`, `op`) в `FTS5` с wildcard `*"`. В результате в `Q3` единственным FTS-попаданием стало слово `"на"` в заметке про `Auto-Hatch`, а в `Q8` `"от"` сматчилось с `"Отказались"` в заметке про питомцев!
3. **Эффект графовой накрутки в `Q7` (ключевая находка):** прямая проверка SQLite FTS5 показала, что в `Q7` узел `Endgame Rift Trials, WinterCitadel Co-Op & Fall-Recovery` занял **#1 место в FTS5 (`bm25 = -8.232`, в 3 раза сильнее #2)**. Однако в `hybrid_recall` (`queries.rs:1180`) выполняется бесконтрольное суммирование `*entry += propagated` по всем входящим путям глубины 1 и 2. Плотный треугольник `episodic`-багфиксов + хаб `3D Craft` (9 рёбер) суммировал баллы друг от друга (`0.078`, `0.065`, `0.061`, `0.057`) и вытеснил победителя FTS5 за пределы топ-4!

### 4.2. Проверка `memory_reinforce`
Вызов `memory_reinforce` для 4 полезных узлов (`boost = 2.5`) выполнился за **16.8 мс** и корректно обновил память по правилу Хебба:
- `core`-узлы: `strength` вырос `14.0 -> 16.5`, `accessCount +1`.
- `episodic`-узел (`node-2b326ee7`): `strength` вырос `6.0 -> 8.5`, `accessCount 2 -> 3`.
- Связанные синапсы: `fire_count` увеличился `1 -> 2`, веса выросли на `+0.06` (одна вершина в списке, например `0.675 -> 0.735`) и на `+0.12` (обе вершины в списке, например `0.646 -> 0.766`).

---

## 5. Проверка детектора противоречий и `node_revisions`

Оба целевых теста конфликта через `memory_commit` сработали и сохранили историю без удаления/перезаписи исходных узлов:

1. **Явная замена правила (cue `"отказались"`):**
   - Записан узел `Pet Replication Architecture Update` (`node-7005f120`), отменяющий `Server-Marker / Client-PivotTo`.
   - Детектор вернул `hasContradiction: true`, `severity: "high"`, `similarity: 0.421`, создал ребро `contradicts` (`weight = 0.85`) и неизменяемую запись `rev-17547551` в `node_revisions` с полным текстом предыдущего правила.
2. **Изменение числового параметра без стоп-слов замены:**
   - Записан узел `DataStore Session Locking & Profile Sanitization Timeout` (`node-e0b6205a`) с изменёнными лимитами `LOCK_TIMEOUT = 300`, `AUTOSAVE_INTERVAL = 120`, `ProcessedReceipts = 100`.
   - Детектор вернул `hasContradiction: true`, `severity: "medium"`, `similarity: 0.774`, причину `"Изменение числового параметра/порта (18, 50 → 300, 120)"`, создал ребро `contradicts` (`weight = 0.85`) и запись `rev-ed9055d2` в `node_revisions`.
3. **Найденный дефект детектора (`extract_port_or_version_tokens`, `queries.rs:1473`):**
   - Разделитель `,` дробит числа с разделителем тысяч (`80,000` → `80` и `000`), а эвристика реагирует на любые 2–5-значные числа при `similarity >= 0.42` без привязки к имени параметра. Это привело к ложному противоречию между таблицей стоимостей Rebirth (`80,000`) и конфигом яиц питомцев (`950, 30, 120, 10, 50`).

---

## 6. Проверка «Фазы сна» (`sleep_consolidation`) и забывания Эббингауза

1. **Консолидация дубликатов на живом картридже (`roblox-field-test.brain`):**
   - Добавлены 2 около-дубликата `Auto-Hatch Double-Call Race & Wing Flutter Fix` (с разными тегами `#bugfix #pets #autohatch` и `#regression #altar` и явными связями `fixes` / `relates_to`).
   - `sleep::run_consolidation` отработал за **5 мс**: `mergedDuplicates = 1`, `archivedNodes = 0`, `decayedEdges = 55`, `prunedEdges = 0`, `relinkedEdges = 2`, `tokensSavedEstimate = 78`.
   - Узлы сжались (`21 -> 20`), рёбра перенеслись (`60 -> 58`), выживший узел `node-9487e736` объединил оба блока контента и теги, а его `strength` вырос с `6.0` до `7.5`.
   - **Нюансы:**
     * Узел с чуть другим заголовком (`"Fix Auto-Hatch Double-Call Race & Wing Flutter Jitter"`) не был объединён с `"Auto-Hatch Double-Call Race & Wing Flutter Fix"`, так как `sim < 0.90` и заголовки не совпали дословно.
     * Все 55 рёбер получили затухание `0.94x` сразу же в момент сна, хотя были созданы за 1 секунду до запуска консолидации (нет проверки возраста `last_fired_at`).
2. **Симуляция 30 дней простоя (на изолированной копии `forgetting_copy.brain`):**
   - После `simulate_forgetting(..., 30.0)` + `run_consolidation` (время **2 мс**): **13** незакреплённых узлов (`semantic`/`episodic`) переведены в `archive` (`tokensSavedEstimate = 1829`), тогда как все **7** закреплённых `core`-узлов сохранили `retention = 1.0`.

---

## 7. Точки роста для следующей версии CortexGraph

1. **Подключить реальную мультиязычную ONNX-модель эмбеддингов (например, `multilingual-e5-small` / `bge-m3` int8):** это сразу закроет 0%-ный провал на RU/EN перефразах и синонимах (`Q3`, `Q5`, `Q6`, `Q8`), где 384-мерный FNV-хеш принципиально бессилен.
2. **Исправить баг `run_mcp_stdio()` (`src-tauri/src/lib.rs:461`):** открывать существующие пользовательские картриджи через `BrainDatabase::open_cartridge()` вместо `open()`, чтобы пустые проектные картриджи не загрязнялись стартовыми демо-узлами при первом MCP-вызове.
3. **Ограничить графовое усиление в `hybrid_recall` (`queries.rs:1180`):** заменить неограниченное суммирование `*entry += propagated` на `max` или затухающий `top-k` с нормировкой по степени узла (`degree penalty`), чтобы 1–2-шаговые хабы не вытесняли прямые попадания FTS5 (`hop = 0`, как в `Q7`).
4. **Очистить `build_fts_query` от коротких стоп-слов (`queries.rs:1393`):** поднять минимальную длину токена до 3 символов (либо отфильтровать RU/EN стоп-слова вроде `на`, `от`, `при`, `is`, `to`, `of`, `in`) и убрать wildcard `*` с коротких 2-буквенных обрывков.
5. **Уточнить детектор числовых конфликтов и авто-связывание (`queries.rs`):**
   - Не бить числа по запятой внутри `80,000`; сравнивать числа только если рядом совпадает идентификатор/ключ параметра (`LOCK_TIMEOUT`, `port`, `timeout`, `interval`, `v\d+`), подняв порог `similarity` или требуя общих ключевых якорей.
   - Запретить вывод отношения `fixes` между двумя `episodic`-узлами (`fixes` допустим только к `core`/`semantic`) и чуть поднять порог фонового авто-связывания (`combined >= 0.22`), чтобы снизить гравитацию первых хабов.
6. **Расширить набор MCP-инструментов (`src-tauri/src/mcp/server.rs`):** добавить `memory_sleep` (запуск консолидации из агента), `memory_cartridge` (`list`/`create`/`switch`/`bind`), `memory_revisions` (чтение истории конфликтов `node_revisions`) и `memory_update` / `memory_delete` для исправления устаревших или ошибочно созданных нейронов.
7. **Устойчивость `cartridges.json` и возраста синапсов во сне:** в `load_registry()` обрезать UTF-8 BOM (`raw.trim_start_matches('\u{feff}')`) и логировать ошибку парсинга вместо тихого сброса реестра; в `sleep.rs` применять `EDGE_DECAY_FACTOR` только к рёбрам, чей `last_fired_at` старше заданного окна покоя (например, > 24 часов).

---

## 8. Верификация исправлений (`90c802e`, v0.2.0) и разбор остаточных 2/13 промахов

После реализации исправлений в коммите `90c802e` (`open_brain_for_mcp`, очистка UTF-8 BOM, ключеванный разбор чисел с разделителями тысяч, нормировка 2-hop обхода по степени узла, очистка `build_fts_query`, обновление `LocalEmbedder`, добавление MCP-инструментов `memory_sleep`, `memory_revisions`, `memory_status`) выполнен контрольный прогон на том же наборе `D:\AetherForge`:

- **Пустой картридж в `--mcp-stdio`:** `nodeCount = 0` (демо-узлы больше не подмешиваются).
- **Ложные противоречия при загрузке 17 узлов:** `0` (было `1`).
- **Тесты и сборка:** `cargo test` (`18 passed; 0 failed`), `npm run check` (`0 errors, 0 warnings`), `npm run build` и `cargo build --release` (Exit `0`).
- **Попадание в топ-4 на `Q1..Q8`:** выросло с **5/13 (38.5%, 3/8 запросов)** до **11/13 (84.6%, релевантные узлы найдены во всех 8/8 запросов)** при задержке **18.6–21.4 мс**.

### Что именно составило остаточные 2/13 промаха
1. **`Q3` (`"почему игрока телепортировало обратно на предыдущий остров при смене мира"` — 1/2):**
   - **#1 место (`hop=0, score=0.01836`):** найден основной целевой узел `Fix Cross-World lastSafeGroundCF Snap-Back Bug`.
   - **Не попал в топ-4:** вторичный узел `Endgame Rift Trials, WinterCitadel Co-Op & Fall-Recovery`, где падения упомянуты лишь одной фразой в конце (`for void fall recovery`) без терминов про телепорт и смену мира.
2. **`Q7` (`"Co-op boss HP scaling WinterCitadel RiftSanctuary Dash i-frames"` — 1/2):**
   - **#1 место (`hop=0, score=0.05908`):** найден основной узел `Endgame Rift Trials, WinterCitadel Co-Op & Fall-Recovery`.
   - **Не попал в топ-4:** вторичный узел `Zero-Trust Server Authority & SecurityGuard`, пересекающийся с этим длинным 7-словным мульти-интент запросом лишь по одному фрагменту в конце (`i-frames` / `IsDashInvulnerable`), из-за чего места #2–#4 заняли `episodic`-узлы (`Fix ImportedBossModels`, `Fix Cross-World`, `Fix UI Modal Lock`) с большей плотностью слов про боссов и арены.

**Решение:** **не трогать эвристики сейчас, оставить на следующий этап после живой обкатки.** В обоих случаях главный целевой узел стабильно занимает **#1 место (`hop = 0`)**, а оба промаха приходятся на вторичные перекрёстные узлы (побочное упоминание и одиночный хвост составного запроса). Дальнейшая подгонка весов под `Q3`/`Q7` создаёт риск переобучения; возвращаться к этому стоит только на реальных логах запросов (или при переходе на ONNX-эмбеддер / разбиение мульти-интент запросов агентом).
