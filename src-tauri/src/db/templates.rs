use serde::{Deserialize, Serialize};

use super::queries::{commit_node, CommitNodeInput, EdgeRelation, NodeType};
use super::{BrainDatabase, DbError};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CartridgeTemplateId {
    Blank,
    Demo,
    RobloxGamedev,
    WebSaas,
    AiAutomation,
    PersonalKnowledge,
}

impl CartridgeTemplateId {
    pub fn from_str_opt(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_lowercase).as_deref() {
            Some("demo") | Some("starter") => Self::Demo,
            Some("roblox_gamedev") | Some("roblox") => Self::RobloxGamedev,
            Some("web_saas") | Some("web") | Some("saas") => Self::WebSaas,
            Some("ai_automation") | Some("ai") | Some("automation") => Self::AiAutomation,
            Some("personal_knowledge") | Some("pkm") | Some("personal") => Self::PersonalKnowledge,
            _ => Self::Blank,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CartridgeTemplateInfo {
    pub id: String,
    pub title: String,
    pub description: String,
    pub badge: String,
    pub preview_nodes: usize,
}

pub fn list_cartridge_templates() -> Vec<CartridgeTemplateInfo> {
    vec![
        CartridgeTemplateInfo {
            id: "blank".to_string(),
            title: "Чистый картридж".to_string(),
            description: "Пустой .brain без узлов — идеально для нового проекта с нуля или авто-скана.".to_string(),
            badge: "0 узлов".to_string(),
            preview_nodes: 0,
        },
        CartridgeTemplateInfo {
            id: "demo".to_string(),
            title: "Демо-граф CortexGraph".to_string(),
            description: "Базовый граф возможностей CortexGraph: RRF, кривая забывания, MCP и Фаза сна.".to_string(),
            badge: "8 узлов".to_string(),
            preview_nodes: 8,
        },
        CartridgeTemplateInfo {
            id: "roblox_gamedev".to_string(),
            title: "Roblox / GameDev".to_string(),
            description: "Серверная безопасность Luau, DataStore/ProfileService, ProcessReceipt, экономика и анти-эксплойт.".to_string(),
            badge: "6 узлов".to_string(),
            preview_nodes: 6,
        },
        CartridgeTemplateInfo {
            id: "web_saas".to_string(),
            title: "Web / SaaS & API".to_string(),
            description: "Auth/RBAC, миграции БД и индексы, идемпотентность API, кэширование UI и наблюдаемость.".to_string(),
            badge: "5 узлов".to_string(),
            preview_nodes: 5,
        },
        CartridgeTemplateInfo {
            id: "ai_automation".to_string(),
            title: "AI / Automation".to_string(),
            description: "Бюджет контекста агентов, политика tool-calling и ретраев, eval-гейты и гигиена памяти.".to_string(),
            badge: "5 узлов".to_string(),
            preview_nodes: 5,
        },
        CartridgeTemplateInfo {
            id: "personal_knowledge".to_string(),
            title: "Personal Knowledge".to_string(),
            description: "Атомарные заметки Zettelkasten, хабы (MOC), журнал решений и интервальное повторение.".to_string(),
            badge: "5 узлов".to_string(),
            preview_nodes: 5,
        },
    ]
}

struct TemplateSeedNode {
    title: &'static str,
    content: &'static str,
    node_type: NodeType,
    pinned: bool,
    tags: &'static str,
    link_to_prev_idx: Option<(usize, EdgeRelation)>,
}

pub fn apply_cartridge_template(
    db: &BrainDatabase,
    template: CartridgeTemplateId,
) -> Result<usize, DbError> {
    match template {
        CartridgeTemplateId::Blank => Ok(0),
        CartridgeTemplateId::Demo => {
            super::queries::seed_if_empty(db)?;
            let count = db.with_conn(|conn| {
                conn.query_row("SELECT COUNT(*) FROM nodes", [], |row| row.get::<_, i64>(0))
                    .map_err(super::map_sqlite_error)
            })?;
            Ok(count.max(0) as usize)
        }
        CartridgeTemplateId::RobloxGamedev => seed_nodes_list(db, roblox_template_nodes()),
        CartridgeTemplateId::WebSaas => seed_nodes_list(db, web_saas_template_nodes()),
        CartridgeTemplateId::AiAutomation => seed_nodes_list(db, ai_automation_template_nodes()),
        CartridgeTemplateId::PersonalKnowledge => {
            seed_nodes_list(db, personal_knowledge_template_nodes())
        }
    }
}

fn seed_nodes_list(db: &BrainDatabase, specs: &[TemplateSeedNode]) -> Result<usize, DbError> {
    let mut created_ids: Vec<String> = Vec::with_capacity(specs.len());
    for spec in specs {
        let (link_to_id, relation) = match spec.link_to_prev_idx {
            Some((idx, rel)) => (created_ids.get(idx).cloned(), Some(rel)),
            None => (None, None),
        };
        let res = commit_node(
            db,
            CommitNodeInput {
                title: spec.title.to_string(),
                content: spec.content.to_string(),
                node_type: spec.node_type,
                pinned: Some(spec.pinned),
                link_to_id,
                relation,
                file_path: None,
                file_hash: None,
                source_kind: Some("template".to_string()),
                confidence: Some(1.0),
                tags: Some(spec.tags.to_string()),
            },
        )?;
        created_ids.push(res.node.id);
    }
    Ok(created_ids.len())
}

fn roblox_template_nodes() -> &'static [TemplateSeedNode] {
    &[
        TemplateSeedNode {
            title: "Архитектурный инвариант: Server Authoritative Security",
            content: "Любая логика валюты, наград, урона и покупок валидируется строго на сервере (`ServerScriptService`). Клиент отправляет только намерение через `RemoteEvent`/`RemoteFunction` с проверкой cooldown и дистанции.\n\n#roblox #security #luau",
            node_type: NodeType::Core,
            pinned: true,
            tags: "roblox,security,server,luau",
            link_to_prev_idx: None,
        },
        TemplateSeedNode {
            title: "Сохранение данных: DataStore / ProfileService и Session Locking",
            content: "Все профили игроков защищены session-lock при телепортации и перезаходе. Критические покупки (`ProcessReceipt`) дедуплицируются по `PurchaseId` до возврата `Enum.ProductPurchaseDecision.PurchaseGranted`.\n\n#datastore #monetize #receipt",
            node_type: NodeType::Core,
            pinned: true,
            tags: "roblox,datastore,receipt,monetize",
            link_to_prev_idx: Some((0, EdgeRelation::DependsOn)),
        },
        TemplateSeedNode {
            title: "Производительность Luau: без утечек соединений и тяжёлых RenderStepped",
            content: "Подписки `RBXScriptConnection` и временные инстансы привязываются к Maid/Trove и очищаются при `PlayerRemoving` или уничтожении UI. Избегать аллокаций таблиц и `FindFirstChild` в горячих кадровых циклах.\n\n#perf #luau #memory",
            node_type: NodeType::Semantic,
            pinned: true,
            tags: "roblox,perf,luau,memory",
            link_to_prev_idx: Some((0, EdgeRelation::PartOf)),
        },
        TemplateSeedNode {
            title: "Структура модулей и типизация `--!strict`",
            content: "Новые сервисы и контроллеры пишутся в `--!strict` режиме Luau. Общие типы и константы баланса выносятся в `ReplicatedStorage/Shared` без циклических `require()`.\n\n#architecture #luau",
            node_type: NodeType::Semantic,
            pinned: false,
            tags: "roblox,architecture,luau",
            link_to_prev_idx: Some((0, EdgeRelation::PartOf)),
        },
        TemplateSeedNode {
            title: "Экономика игры и защита от инфляции наград",
            content: "Все множители (`combo`, `pets`, `rebirth`) пересчитываются единой серверной функцией с явными верхними порогами (`cap`). UI показывает только форматированное значение с сервера.\n\n#economy #balance #combo",
            node_type: NodeType::Semantic,
            pinned: false,
            tags: "roblox,economy,balance",
            link_to_prev_idx: Some((1, EdgeRelation::RelatesTo)),
        },
        TemplateSeedNode {
            title: "Чек-лист релиза: Playtest в 2+ клиента и проверка телеметрии",
            content: "Перед публикацией плейса обязательно прогонять Local Server на 2+ игрока: проверять репликацию состояний, `TeleportService` fallback и отсутствие ошибок в Output.\n\n#qa #release",
            node_type: NodeType::Episodic,
            pinned: false,
            tags: "roblox,qa,testing",
            link_to_prev_idx: Some((2, EdgeRelation::RelatesTo)),
        },
    ]
}

fn web_saas_template_nodes() -> &'static [TemplateSeedNode] {
    &[
        TemplateSeedNode {
            title: "Auth, RBAC и защита границ тенантов",
            content: "Каждый API-обработчик проверяет сессию/JWT и принадлежность ресурса `tenant_id`/`user_id` на сервере (RLS или явный scope в запросе). Секреты и токены никогда не логируются и не попадают в клиентский бандл.\n\n#auth #security #rbac",
            node_type: NodeType::Core,
            pinned: true,
            tags: "web,auth,security,rbac",
            link_to_prev_idx: None,
        },
        TemplateSeedNode {
            title: "Схема БД, миграции и гигиена индексов",
            content: "Изменения схемы оформляются только через обратимые миграции; внешние ключи и частые `WHERE`/`ORDER BY` колонки покрываются индексами. Избегать N+1 запросов на списочных эндпоинтах.\n\n#database #migrations #sql",
            node_type: NodeType::Core,
            pinned: true,
            tags: "web,database,sql,migrations",
            link_to_prev_idx: Some((0, EdgeRelation::DependsOn)),
        },
        TemplateSeedNode {
            title: "Контракты API, валидация и идемпотентность",
            content: "Входные DTO валидируются строгой схемой на границе роута. Платёжные вебхуки и мутации с ретраями используют `Idempotency-Key` и возвращают единый формат ошибок.\n\n#api #rest #validation",
            node_type: NodeType::Semantic,
            pinned: true,
            tags: "web,api,validation",
            link_to_prev_idx: Some((0, EdgeRelation::PartOf)),
        },
        TemplateSeedNode {
            title: "Состояние фронтенда, кэш и оптимистичные обновления",
            content: "Инвалидация кэша привязана к мутациям; формы блокируют двойной сабмит, а фоновые ошибки отображаются пользователю с возможностью повторить запрос.\n\n#frontend #ui #cache",
            node_type: NodeType::Semantic,
            pinned: false,
            tags: "web,frontend,ui,cache",
            link_to_prev_idx: Some((2, EdgeRelation::RelatesTo)),
        },
        TemplateSeedNode {
            title: "Наблюдаемость: структурированные логи и SLO по ошибкам",
            content: "Критические фоновые джобы и 5xx ошибки пишутся с `request_id` и контекстом (без PII). Деплой сопровождается healthcheck и проверкой миграций.\n\n#observability #ops",
            node_type: NodeType::Episodic,
            pinned: false,
            tags: "web,observability,ops",
            link_to_prev_idx: Some((1, EdgeRelation::RelatesTo)),
        },
    ]
}

fn ai_automation_template_nodes() -> &'static [TemplateSeedNode] {
    &[
        TemplateSeedNode {
            title: "Бюджет контекста и протокол памяти агента",
            content: "Перед началом задачи агент вызывает `memory_project_overview` и точечный `memory_recall`, а не читает весь репозиторий подряд. После полезного ответа вызывает `memory_reinforce`, а новые решения фиксирует через `memory_commit`.\n\n#agent #memory #tokens",
            node_type: NodeType::Core,
            pinned: true,
            tags: "ai,agent,memory,tokens",
            link_to_prev_idx: None,
        },
        TemplateSeedNode {
            title: "Политика Tool Calling, ретраев и таймаутов",
            content: "Внешние API-вызовы выполняются с жёсткими таймаутами, экспоненциальным backoff и лимитом шагов, чтобы агент не зацикливался на повторяющихся ошибках.\n\n#tools #reliability #retry",
            node_type: NodeType::Core,
            pinned: true,
            tags: "ai,tools,retry,reliability",
            link_to_prev_idx: Some((0, EdgeRelation::DependsOn)),
        },
        TemplateSeedNode {
            title: "Границы песочницы и защита секретов",
            content: "Промпты и логи не должны содержать API-ключей. Необратимые действия (удаление данных, отправка вовне, продакшн-деплой) требуют явного подтверждения или dry-run проверки.\n\n#security #sandbox #secrets",
            node_type: NodeType::Semantic,
            pinned: true,
            tags: "ai,security,sandbox",
            link_to_prev_idx: Some((0, EdgeRelation::PartOf)),
        },
        TemplateSeedNode {
            title: "Eval-набор и регрессионные гейты качества",
            content: "Каждое изменение системного промпта, ранжирования или пайплайна проверяется на эталонных кейсах (точность, формат JSON, стоимость токенов и отсутствие галлюцинаций).\n\n#eval #testing #quality",
            node_type: NodeType::Semantic,
            pinned: false,
            tags: "ai,eval,testing",
            link_to_prev_idx: Some((1, EdgeRelation::RelatesTo)),
        },
        TemplateSeedNode {
            title: "Гигиена графа: регулярная «Фаза сна» и разрешение конфликтов",
            content: "Устаревшие инструкции не удаляются молча — фиксируются через `contradicts` и `node_revisions`. Перед сном создаётся автоматический снимок `.brain` для безопасного отката.\n\n#sleep #revisions",
            node_type: NodeType::Episodic,
            pinned: false,
            tags: "ai,sleep,revisions",
            link_to_prev_idx: Some((0, EdgeRelation::DerivedFrom)),
        },
    ]
}

fn personal_knowledge_template_nodes() -> &'static [TemplateSeedNode] {
    &[
        TemplateSeedNode {
            title: "Принцип атомарности заметок (Zettelkasten)",
            content: "Один нейрон = одна законченная мысль, правило или вывод. Заголовок формулируется как утверждение или чёткий тезис, чтобы его легко находил `Recall` и понимали связанные заметки.\n\n#pkm #zettelkasten",
            node_type: NodeType::Core,
            pinned: true,
            tags: "pkm,zettelkasten,notes",
            link_to_prev_idx: None,
        },
        TemplateSeedNode {
            title: "Карты содержания (MOC / Hub-узлы)",
            content: "Крупные темы объединяются в опорные `core`-узлы со ссылками `[[Название]]` и синапсами `part_of` — это позволяет обходить кластеры знаний в 1–2 шага.\n\n#moc #structure",
            node_type: NodeType::Core,
            pinned: true,
            tags: "pkm,moc,structure",
            link_to_prev_idx: Some((0, EdgeRelation::PartOf)),
        },
        TemplateSeedNode {
            title: "Журнал решений и извлечённых уроков",
            content: "Важные выборы (почему выбрали инструмент/подход, какие альтернативы отвергли) фиксируются в `semantic` с датой и контекстом, чтобы не возвращаться к одним и тем же спорам.\n\n#decisions #journal",
            node_type: NodeType::Semantic,
            pinned: false,
            tags: "pkm,decisions,journal",
            link_to_prev_idx: Some((1, EdgeRelation::RelatesTo)),
        },
        TemplateSeedNode {
            title: "Интервальное повторение и кривая забывания",
            content: "Полезные заметки, к которым вы возвращаетесь, укрепляйте кнопкой «Подкрепить» (`retention -> 100%`). Второстепенные черновики естественно уходят в архив при «Фазе сна».\n\n#ebbinghaus #learning",
            node_type: NodeType::Semantic,
            pinned: false,
            tags: "pkm,ebbinghaus,learning",
            link_to_prev_idx: Some((0, EdgeRelation::DerivedFrom)),
        },
        TemplateSeedNode {
            title: "Еженедельный обзор и консолидация графа",
            content: "Раз в неделю запускайте «Фазу сна» для склейки дублей, проверяйте раздел «Здоровье мозга» и очищайте слабые эпизодические заметки.\n\n#review #sleep",
            node_type: NodeType::Episodic,
            pinned: false,
            tags: "pkm,review,sleep",
            link_to_prev_idx: Some((3, EdgeRelation::RelatesTo)),
        },
    ]
}
