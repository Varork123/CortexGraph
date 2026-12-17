import type {
  AgentActivityEvent,
  BrainHealthReport,
  BrainSnapshotInfo,
  CartridgeRegistrySummary,
  CartridgeTemplateInfo,
  ContradictionFlag,
  CreateNodeInput,
  EdgeRelation,
  GraphSnapshot,
  LayerFilter,
  LinkedNodeSummary,
  McpClientStatus,
  McpInstallSummary,
  MemoryEdge,
  MemoryNode,
  NodeRevisionRecord,
  NodeType,
  ObsidianImportReport,
  ObsidianImportResult,
  ProjectScanReport,
  RecallResult,
  RecallTrace,
  RecallTraceEdge,
  RecallTraceHit,
  RestoreSnapshotResult,
  RoiMetrics,
  SleepReport,
  SynapsePulse,
  UiPreferences,
  UpdateNodeInput,
} from '../types/graph';

const DAY_MS = 86_400_000;
const ARCHIVE_RETENTION_THRESHOLD = 0.25;
const AT_RISK_RETENTION_THRESHOLD = 0.45;
const ONBOARDING_STORAGE_KEY = 'cortexgraph:onboarding_completed';

const FALLBACK_TEMPLATES: CartridgeTemplateInfo[] = [
  {
    id: 'blank',
    title: 'Чистый картридж',
    description: 'Пустой .brain без узлов — идеально для нового проекта с нуля или авто-скана.',
    badge: '0 узлов',
    previewNodes: 0,
  },
  {
    id: 'demo',
    title: 'Демо-граф CortexGraph',
    description: 'Базовый граф возможностей CortexGraph: RRF, кривая забывания, MCP и Фаза сна.',
    badge: '8 узлов',
    previewNodes: 8,
  },
  {
    id: 'roblox_gamedev',
    title: 'Roblox / GameDev',
    description: 'Серверная безопасность Luau, DataStore/ProfileService, ProcessReceipt, экономика и анти-эксплойт.',
    badge: '6 узлов',
    previewNodes: 6,
  },
  {
    id: 'web_saas',
    title: 'Web / SaaS & API',
    description: 'Auth/RBAC, миграции БД и индексы, идемпотентность API, кэширование UI и наблюдаемость.',
    badge: '5 узлов',
    previewNodes: 5,
  },
  {
    id: 'ai_automation',
    title: 'AI / Automation',
    description: 'Бюджет контекста агентов, политика tool-calling и ретраев, eval-гейты и гигиена памяти.',
    badge: '5 узлов',
    previewNodes: 5,
  },
  {
    id: 'personal_knowledge',
    title: 'Personal Knowledge',
    description: 'Атомарные заметки Zettelkasten, хабы (MOC), журнал решений и интервальное повторение.',
    badge: '5 узлов',
    previewNodes: 5,
  },
];

interface CommitNodeResult {
  node: MemoryNode;
  createdEdges: MemoryEdge[];
  linkedNodes?: LinkedNodeSummary[];
  potentialContradictions: string[];
  contradictionFlags: ContradictionFlag[];
}

interface SynapsePulsePayload {
  query: string;
  matchedNodeIds: string[];
  activatedEdgeKeys: string[];
  estimatedTokensSaved: number;
  hits?: RecallTraceHit[];
  source?: string;
}

interface NodeCommittedEventPayload {
  node: MemoryNode;
  linkedNodes?: LinkedNodeSummary[];
  potentialContradictions: string[];
  contradictionFlags?: ContradictionFlag[];
  source?: string;
}

function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

function estimateTokens(text: string): number {
  const trimmed = text.trim();
  if (!trimmed) return 0;
  return Math.max(12, Math.ceil(trimmed.length / 3.5));
}

function createPreviewSeedData(): { nodes: MemoryNode[]; edges: MemoryEdge[] } {
  const now = Date.now();
  const nodes: MemoryNode[] = [
    {
      id: 'core-architecture',
      title: 'CortexGraph Core',
      content:
        'Локальная нейронная память (~15-25 MB) на Rust + Tauri v2 + Svelte 5. Единый файл `default.brain` на SQLite (sqlite-vec + FTS5).',
      nodeType: 'core',
      pinned: true,
      strength: 18,
      retention: 1.0,
      accessCount: 24,
      tokenEstimate: 640,
      createdAt: now - 14 * DAY_MS,
      lastAccessedAt: now - 3_600_000,
      updatedAt: now - 3_600_000,
    },
    {
      id: 'sem-sqlite-vec',
      title: 'SQLite + sqlite-vec + FTS5',
      content:
        'Гибридный поиск RRF объединяет косинусную близость (`vec_nodes`), BM25 (`fts_nodes`) и обход синапсов (`edges`).',
      nodeType: 'semantic',
      pinned: true,
      strength: 12,
      retention: 0.96,
      accessCount: 15,
      tokenEstimate: 520,
      createdAt: now - 10 * DAY_MS,
      lastAccessedAt: now - 2 * DAY_MS,
      updatedAt: now - 2 * DAY_MS,
    },
  ];

  const edges: MemoryEdge[] = [
    {
      sourceId: 'core-architecture',
      targetId: 'sem-sqlite-vec',
      relation: 'depends_on',
      weight: 0.92,
      fireCount: 14,
      lastFiredAt: now - 3_600_000,
    },
  ];

  return { nodes, edges };
}

class BrainStore {
  private previewSeed = isTauriRuntime() ? { nodes: [], edges: [] } : createPreviewSeedData();

  nodes = $state<MemoryNode[]>(this.previewSeed.nodes);
  edges = $state<MemoryEdge[]>(this.previewSeed.edges);
  selectedNodeId = $state<string | null>(this.previewSeed.nodes[0]?.id ?? null);
  selectedNodeIds = $state<string[]>(this.previewSeed.nodes[0]?.id ? [this.previewSeed.nodes[0].id] : []);
  multiSelectMode = $state<boolean>(false);
  highlightedNodeIds = $state<string[]>([]);
  highlightedEdgeKeys = $state<string[]>([]);
  contradictionNodeIds = $state<string[]>([]);
  latestContradictionFlags = $state<ContradictionFlag[]>([]);
  pulses = $state<SynapsePulse[]>([]);
  layerFilter = $state<LayerFilter>('all');
  canvasSearch = $state<string>('');
  recallFocus = $state<string>('');
  lastRecallTrace = $state<RecallTrace | null>(null);
  idleDaysSimulation = $state<number>(0);
  tokensSaved = $state<number>(0);
  recallsCount = $state<number>(0);
  ramUsageMb = $state<number>(0);
  activeBrainName = $state<string>('default.brain');
  activeBrainPath = $state<string>('');
  lastSleepAt = $state<number | null>(null);
  lastSleepReport = $state<SleepReport | null>(null);
  isRecalling = $state<boolean>(false);
  recallError = $state<string>('');
  recallStatusKind = $state<'idle' | 'loading' | 'success' | 'empty' | 'error'>('idle');
  lastRecallQuery = $state<string>('');
  lastRecallSummary = $state<string>('');
  lastCommitSummary = $state<string>('');
  cartridgeStatus = $state<string>('');
  cartridgeRegistry = $state<CartridgeRegistrySummary | null>(null);
  cartridgeTemplates = $state<CartridgeTemplateInfo[]>(FALLBACK_TEMPLATES);
  mcpSummary = $state<McpInstallSummary | null>(null);
  brainHealth = $state<BrainHealthReport | null>(null);
  snapshots = $state<BrainSnapshotInfo[]>([]);
  lastScanReport = $state<ProjectScanReport | null>(null);
  isScanningProject = $state<boolean>(false);
  isSleeping = $state<boolean>(false);
  isBackendConnected = $state<boolean>(isTauriRuntime());
  linkingFromNodeId = $state<string | null>(null);
  linkingRelation = $state<EdgeRelation>('relates_to');
  addFormRequestNonce = $state<number>(0);
  addFormPreferLinked = $state<boolean>(false);
  cameraResetNonce = $state<number>(0);
  focusNodesNonce = $state<number>(0);
  focusTargetIds = $state<string[]>([]);
  showCartridgeModal = $state<boolean>(false);
  showMcpModal = $state<boolean>(false);
  showHealthModal = $state<boolean>(false);
  showCommandPalette = $state<boolean>(false);
  showOnboarding = $state<boolean>(false);
  onboardingCompleted = $state<boolean>(false);
  lastObsidianImportReport = $state<ObsidianImportReport | null>(null);
  agentActivity = $state<AgentActivityEvent | null>(null);
  agentActivityLog = $state<AgentActivityEvent[]>([]);

  selectedNode = $derived.by<MemoryNode | null>(() => {
    if (!this.selectedNodeId) return null;
    return this.nodes.find((n) => n.id === this.selectedNodeId) ?? null;
  });

  contradictionCount = $derived.by<number>(
    () => this.edges.filter((e) => e.relation === 'contradicts').length
  );

  conflictNodeSet = $derived.by<Set<string>>(() => {
    const set = new Set<string>(this.contradictionNodeIds);
    for (const edge of this.edges) {
      if (edge.relation === 'contradicts') {
        set.add(edge.sourceId);
        set.add(edge.targetId);
      }
    }
    return set;
  });

  staleNodeSet = $derived.by<Set<string>>(() => {
    const set = new Set<string>();
    if (this.brainHealth) {
      for (const entry of this.brainHealth.staleFiles) {
        set.add(entry.nodeId);
      }
    }
    return set;
  });

  visibleNodes = $derived.by<MemoryNode[]>(() => {
    switch (this.layerFilter) {
      case 'all':
        return this.nodes;
      case 'conflicts': {
        const conflicts = this.conflictNodeSet;
        return this.nodes.filter((n) => conflicts.has(n.id));
      }
      case 'at_risk':
        return this.nodes.filter(
          (n) => !n.pinned && n.nodeType !== 'core' && n.nodeType !== 'archive' && n.retention < AT_RISK_RETENTION_THRESHOLD
        );
      case 'stale': {
        const stale = this.staleNodeSet;
        return this.nodes.filter((n) => stale.has(n.id));
      }
      default:
        return this.nodes.filter((n) => n.nodeType === this.layerFilter);
    }
  });

  searchMatchedIds = $derived.by<string[]>(() => {
    const q = this.canvasSearch.trim().toLowerCase();
    if (!q) return [];
    return this.visibleNodes
      .filter((n) => `${n.title} ${n.content} ${n.tags ?? ''} ${n.filePath ?? ''}`.toLowerCase().includes(q))
      .map((n) => n.id);
  });

  mcpConnectedCount = $derived.by<number>(() => {
    if (!this.mcpSummary) return 0;
    return this.mcpSummary.clients.filter((c) => c.connected).length;
  });

  layerCounts = $derived.by<Record<LayerFilter, number>>(() => {
    const conflicts = this.conflictNodeSet;
    const stale = this.staleNodeSet;
    const counts: Record<LayerFilter, number> = {
      all: this.nodes.length,
      core: 0,
      semantic: 0,
      episodic: 0,
      archive: 0,
      conflicts: 0,
      at_risk: 0,
      stale: 0,
    };
    for (const node of this.nodes) {
      counts[node.nodeType] += 1;
      if (conflicts.has(node.id)) counts.conflicts += 1;
      if (
        !node.pinned &&
        node.nodeType !== 'core' &&
        node.nodeType !== 'archive' &&
        node.retention < AT_RISK_RETENTION_THRESHOLD
      ) {
        counts.at_risk += 1;
      }
      if (stale.has(node.id)) counts.stale += 1;
    }
    return counts;
  });

  metrics = $derived.by<RoiMetrics>(() => {
    let activeNodes = 0;
    let archivedNodes = 0;
    let retentionSum = 0;

    for (const node of this.nodes) {
      retentionSum += node.retention;
      if (node.nodeType === 'archive') {
        archivedNodes += 1;
      } else {
        activeNodes += 1;
      }
    }

    return {
      tokensSaved: this.tokensSaved,
      recallsCount: this.recallsCount,
      ramUsageMb: this.ramUsageMb,
      activeNodes,
      archivedNodes,
      avgRetention: this.nodes.length > 0 ? retentionSum / this.nodes.length : 0,
      idleDaysSimulation: this.idleDaysSimulation,
      lastSleepAt: this.lastSleepAt,
    };
  });

  private baseRetentions = new Map<string, number>();
  private agentActivityTimer: ReturnType<typeof setTimeout> | null = null;

  constructor() {
    for (const node of this.nodes) {
      this.baseRetentions.set(node.id, node.retention);
    }
    if (isTauriRuntime()) {
      void this.hydrateFromTauri();
    } else {
      const done = this.readLocalOnboardingFlag();
      this.onboardingCompleted = done;
      this.showOnboarding = !done;
    }
  }

  private readLocalOnboardingFlag(): boolean {
    try {
      return typeof localStorage !== 'undefined' && localStorage.getItem(ONBOARDING_STORAGE_KEY) === '1';
    } catch {
      return false;
    }
  }

  private writeLocalOnboardingFlag(completed: boolean): void {
    try {
      if (typeof localStorage !== 'undefined') {
        if (completed) {
          localStorage.setItem(ONBOARDING_STORAGE_KEY, '1');
        } else {
          localStorage.removeItem(ONBOARDING_STORAGE_KEY);
        }
      }
    } catch {
      // ignore storage errors in restricted contexts
    }
  }

  private async loadOnboardingStatus(): Promise<void> {
    const localDone = this.readLocalOnboardingFlag();
    try {
      const { invoke } = await import('@tauri-apps/api/core');
      const prefs = await invoke<UiPreferences>('get_ui_preferences');
      const completed = prefs.onboardingCompleted || localDone;
      this.onboardingCompleted = completed;
      if (completed && !prefs.onboardingCompleted) {
        void invoke('set_onboarding_completed', { completed: true });
      }
      if (completed) {
        this.writeLocalOnboardingFlag(true);
      }
      this.showOnboarding = !completed;
    } catch {
      this.onboardingCompleted = localDone;
      this.showOnboarding = !localDone;
    }
  }

  openOnboarding(): void {
    this.showOnboarding = true;
  }

  async completeOnboarding(): Promise<void> {
    this.showOnboarding = false;
    this.onboardingCompleted = true;
    this.writeLocalOnboardingFlag(true);
    if (this.isBackendConnected) {
      try {
        const { invoke } = await import('@tauri-apps/api/core');
        await invoke('set_onboarding_completed', { completed: true });
      } catch (err) {
        console.error('Failed to persist onboarding completion:', err);
      }
    }
  }

  private pushAgentActivity(
    kind: AgentActivityEvent['kind'],
    title: string,
    detail: string
  ): void {
    const evt: AgentActivityEvent = {
      id: `act-${crypto.randomUUID().slice(0, 8)}`,
      kind,
      title,
      detail,
      timestamp: Date.now(),
    };
    this.agentActivity = evt;
    this.agentActivityLog = [evt, ...this.agentActivityLog].slice(0, 8);
    if (this.agentActivityTimer) {
      clearTimeout(this.agentActivityTimer);
    }
    this.agentActivityTimer = setTimeout(() => {
      if (this.agentActivity?.id === evt.id) {
        this.agentActivity = null;
      }
    }, 8000);
  }

  dismissAgentActivity(): void {
    this.agentActivity = null;
  }

  private resetTransientUiState(nextSelectedId: string | null): void {
    this.highlightedNodeIds = [];
    this.highlightedEdgeKeys = [];
    this.contradictionNodeIds = [];
    this.latestContradictionFlags = [];
    this.lastRecallTrace = null;
    this.isRecalling = false;
    this.recallError = '';
    this.recallStatusKind = 'idle';
    this.lastRecallQuery = '';
    this.lastRecallSummary = '';
    this.lastCommitSummary = '';
    this.lastSleepReport = null;
    this.idleDaysSimulation = 0;
    this.pulses = [];
    this.layerFilter = 'all';
    this.canvasSearch = '';
    this.linkingFromNodeId = null;
    this.selectedNodeId = nextSelectedId;
    this.selectedNodeIds = nextSelectedId ? [nextSelectedId] : [];
  }

  private applySnapshot(snapshot: GraphSnapshot): void {
    const brainSwitched =
      snapshot.activeBrainPath !== undefined &&
      this.activeBrainPath !== '' &&
      snapshot.activeBrainPath !== this.activeBrainPath;

    this.nodes = snapshot.nodes;
    this.edges = snapshot.edges;
    this.tokensSaved = snapshot.tokensSaved;
    this.recallsCount = snapshot.recallsCount;
    this.ramUsageMb = snapshot.ramUsageMb;
    if (snapshot.activeBrainName) {
      this.activeBrainName = snapshot.activeBrainName;
    }
    if (snapshot.activeBrainPath !== undefined) {
      this.activeBrainPath = snapshot.activeBrainPath;
    }
    this.baseRetentions.clear();
    for (const n of this.nodes) {
      this.baseRetentions.set(n.id, n.retention);
    }
    if (brainSwitched) {
      this.resetTransientUiState(this.nodes[0]?.id ?? null);
    } else if (!this.selectedNodeId || !this.nodes.some((n) => n.id === this.selectedNodeId)) {
      this.selectedNodeId = this.nodes[0]?.id ?? null;
      this.selectedNodeIds = this.selectedNodeId ? [this.selectedNodeId] : [];
    } else {
      const validIds = new Set(this.nodes.map((n) => n.id));
      this.selectedNodeIds = this.selectedNodeIds.filter((id) => validIds.has(id));
      if (this.selectedNodeIds.length === 0 && this.selectedNodeId) {
        this.selectedNodeIds = [this.selectedNodeId];
      }
    }
  }

  private buildTraceEdges(edgeKeys: string[], matchedIds: string[]): RecallTraceEdge[] {
    const nodeMap = new Map(this.nodes.map((n) => [n.id, n]));
    const matchedSet = new Set(matchedIds);
    const keySet = new Set(edgeKeys);
    const result: RecallTraceEdge[] = [];

    for (const edge of this.edges) {
      const fwd = `${edge.sourceId}->${edge.targetId}`;
      const rev = `${edge.targetId}->${edge.sourceId}`;
      const matchesKey = keySet.has(fwd) || keySet.has(rev);
      const connectsMatched =
        edgeKeys.length === 0 &&
        (matchedSet.has(edge.sourceId) || matchedSet.has(edge.targetId));

      if (matchesKey || connectsMatched) {
        result.push({
          sourceId: edge.sourceId,
          targetId: edge.targetId,
          sourceTitle: nodeMap.get(edge.sourceId)?.title ?? edge.sourceId,
          targetTitle: nodeMap.get(edge.targetId)?.title ?? edge.targetId,
          relation: edge.relation,
          weight: edge.weight,
        });
      }
    }
    return result;
  }

  private recordTrace(
    query: string,
    source: 'ui' | 'mcp',
    matchedIds: string[],
    edgeKeys: string[],
    estimatedTokensSaved: number,
    hits?: RecallTraceHit[]
  ): void {
    if (matchedIds.length === 0 && (!hits || hits.length === 0)) return;
    const nodeMap = new Map(this.nodes.map((n) => [n.id, n]));
    const resolvedHits: RecallTraceHit[] =
      hits && hits.length > 0
        ? hits
        : matchedIds
            .map((id) => nodeMap.get(id))
            .filter((n): n is MemoryNode => n !== undefined)
            .map((n, idx) => ({
              id: n.id,
              title: n.title,
              nodeType: n.nodeType,
              hop: idx === 0 ? 0 : 1,
              score: 1 / (idx + 1),
            }));

    this.lastRecallTrace = {
      query,
      source,
      timestamp: Date.now(),
      estimatedTokensSaved,
      hits: resolvedHits,
      edges: this.buildTraceEdges(edgeKeys, matchedIds),
    };
  }

  private async refreshFromTauri(): Promise<void> {
    const { invoke } = await import('@tauri-apps/api/core');
    const snapshot = await invoke<GraphSnapshot>('get_graph_snapshot');
    this.applySnapshot(snapshot);
  }

  private async hydrateFromTauri(): Promise<void> {
    try {
      const { listen } = await import('@tauri-apps/api/event');
      await this.refreshFromTauri();
      this.isBackendConnected = true;
      await Promise.all([
        this.refreshMcpStatus(),
        this.refreshCartridges(),
        this.loadOnboardingStatus(),
        this.refreshBrainHealth(),
        this.refreshCartridgeTemplates(),
      ]);

      await listen<SynapsePulsePayload>('synapse_pulse', (event) => {
        const source = event.payload.source || 'mcp';
        if (source !== 'mcp') {
          return;
        }
        this.highlightedNodeIds = event.payload.matchedNodeIds;
        this.highlightedEdgeKeys = event.payload.activatedEdgeKeys ?? [];
        if (event.payload.estimatedTokensSaved > 0) {
          this.tokensSaved += event.payload.estimatedTokensSaved;
          this.recallsCount += 1;
        }
        if (event.payload.query === 'reinforce') {
          this.pushAgentActivity(
            'reinforce',
            'Агент укрепил память',
            `Подкреплено нейронов: ${event.payload.matchedNodeIds.length}`
          );
        } else if (event.payload.query === 'wal-sync') {
          this.pushAgentActivity(
            'recall',
            'Синхронизация внешней базы',
            `Обновлено нейронов: ${event.payload.matchedNodeIds.length}`
          );
        } else if (event.payload.query) {
          this.recordTrace(
            event.payload.query,
            'mcp',
            event.payload.matchedNodeIds,
            event.payload.activatedEdgeKeys,
            event.payload.estimatedTokensSaved,
            event.payload.hits
          );
          this.pushAgentActivity(
            'recall',
            `Агент читает память: «${event.payload.query}»`,
            event.payload.matchedNodeIds.length > 0
              ? `Найдено ${event.payload.matchedNodeIds.length} узл. · сэкономлено ~${event.payload.estimatedTokensSaved} ток.`
              : 'Совпадений не найдено'
          );
        }
        this.emitPulsesForRecall(event.payload.matchedNodeIds, event.payload.activatedEdgeKeys ?? []);
      });

      await listen<NodeCommittedEventPayload>('brain://node-committed', (event) => {
        const committed = event.payload.node;
        const linked = event.payload.linkedNodes ?? [];
        const contradictions = event.payload.potentialContradictions ?? [];
        const flags = event.payload.contradictionFlags ?? [];
        const source = event.payload.source || 'mcp';
        if (contradictions.length > 0) {
          this.contradictionNodeIds = Array.from(
            new Set([...this.contradictionNodeIds, committed.id, ...contradictions])
          );
        }
        if (flags.length > 0) {
          this.latestContradictionFlags = flags;
        }
        if (source === 'mcp') {
          this.highlightedNodeIds = [committed.id, ...linked.map((l) => l.id)];
          if (flags.length > 0) {
            this.pushAgentActivity(
              'contradiction',
              `Агент зафиксировал противоречие: «${committed.title}»`,
              flags[0]?.reason ?? 'Проверьте историю ревизий'
            );
          } else {
            this.pushAgentActivity(
              'commit',
              `Агент записал нейрон: «${committed.title}»`,
              linked.length > 0
                ? `Авто-связано с ${linked.length} узл.: ${linked.map((l) => l.title).slice(0, 2).join(', ')}`
                : `Тип: ${committed.nodeType}`
            );
          }
          void this.refreshFromTauri().then(() => {
            this.emitPulsesForNodes([committed.id]);
            void this.refreshBrainHealth();
          });
        }
      });

      await listen<string[]>('brain://contradiction-detected', (event) => {
        this.contradictionNodeIds = Array.from(
          new Set([...this.contradictionNodeIds, ...event.payload])
        );
      });

      await listen<GraphSnapshot>('brain://graph-synced', (event) => {
        this.applySnapshot(event.payload);
        void this.refreshBrainHealth();
      });
    } catch (err) {
      console.error('Failed to hydrate Tauri backend:', err);
      this.isBackendConnected = false;
      if (this.nodes.length === 0) {
        const seed = createPreviewSeedData();
        this.nodes = seed.nodes;
        this.edges = seed.edges;
        this.selectedNodeId = seed.nodes[0]?.id ?? null;
      }
    }
  }

  selectNode(id: string | null): void {
    if (id && this.multiSelectMode) {
      this.toggleNodeSelection(id);
      return;
    }
    this.selectedNodeId = id;
    this.selectedNodeIds = id ? [id] : [];
  }

  toggleNodeSelection(id: string): void {
    if (this.selectedNodeIds.includes(id)) {
      const next = this.selectedNodeIds.filter((item) => item !== id);
      this.selectedNodeIds = next;
      if (this.selectedNodeId === id) {
        this.selectedNodeId = next[next.length - 1] ?? null;
      }
    } else {
      this.selectedNodeIds = [...this.selectedNodeIds, id];
      this.selectedNodeId = id;
    }
  }

  setSelectedNodeIds(ids: string[]): void {
    const valid = new Set(this.nodes.map((n) => n.id));
    const unique = Array.from(new Set(ids)).filter((id) => valid.has(id));
    this.selectedNodeIds = unique;
    this.selectedNodeId = unique[unique.length - 1] ?? null;
  }

  selectAllVisible(): void {
    this.setSelectedNodeIds(this.visibleNodes.map((n) => n.id));
  }

  clearMultiSelection(): void {
    this.selectedNodeIds = [];
    this.selectedNodeId = null;
  }

  setMultiSelectMode(enabled: boolean): void {
    this.multiSelectMode = enabled;
  }

  async bulkUpdateSelected(nodeType?: NodeType, pinned?: boolean): Promise<void> {
    if (this.selectedNodeIds.length === 0) return;
    const ids = [...this.selectedNodeIds];

    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      const snapshot = await invoke<GraphSnapshot>('bulk_update_memory_nodes', {
        nodeIds: ids,
        nodeType: nodeType ?? null,
        pinned: pinned ?? null,
      });
      this.applySnapshot(snapshot);
      await this.refreshBrainHealth();
      return;
    }

    const idSet = new Set(ids);
    const now = Date.now();
    this.nodes = this.nodes.map((n) => {
      if (!idSet.has(n.id)) return n;
      const nextPinned = pinned ?? n.pinned;
      return {
        ...n,
        nodeType: nodeType ?? n.nodeType,
        pinned: nextPinned,
        retention: nextPinned ? 1.0 : n.retention,
        updatedAt: now,
      };
    });
  }

  async bulkReinforceSelected(): Promise<void> {
    if (this.selectedNodeIds.length === 0) return;
    const ids = [...this.selectedNodeIds];

    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      await invoke('reinforce_memory', { nodeIds: ids, boost: 2.5 });
      await this.refreshFromTauri();
      await this.refreshBrainHealth();
      this.emitPulsesForNodes(ids);
      return;
    }

    const idSet = new Set(ids);
    const now = Date.now();
    this.nodes = this.nodes.map((n) =>
      idSet.has(n.id)
        ? {
            ...n,
            strength: Math.min(30, n.strength + 2.5),
            retention: 1.0,
            nodeType: n.nodeType === 'archive' ? 'semantic' : n.nodeType,
            accessCount: n.accessCount + 1,
            lastAccessedAt: now,
            updatedAt: now,
          }
        : n
    );
    this.emitPulsesForNodes(ids);
  }

  async bulkDeleteSelected(): Promise<void> {
    if (this.selectedNodeIds.length === 0) return;
    const ids = [...this.selectedNodeIds];
    const idSet = new Set(ids);

    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      const snapshot = await invoke<GraphSnapshot>('bulk_delete_memory_nodes', { nodeIds: ids });
      this.selectedNodeIds = [];
      this.selectedNodeId = snapshot.nodes[0]?.id ?? null;
      this.applySnapshot(snapshot);
      await this.refreshBrainHealth();
      return;
    }

    this.nodes = this.nodes.filter((n) => !idSet.has(n.id));
    this.edges = this.edges.filter((e) => !idSet.has(e.sourceId) && !idSet.has(e.targetId));
    this.selectedNodeIds = [];
    this.selectedNodeId = this.nodes[0]?.id ?? null;
  }

  startCanvasLink(sourceId: string, relation: EdgeRelation = 'relates_to'): void {
    this.linkingFromNodeId = sourceId;
    this.linkingRelation = relation;
  }

  cancelCanvasLink(): void {
    this.linkingFromNodeId = null;
  }

  async completeCanvasLink(targetId: string): Promise<void> {
    const sourceId = this.linkingFromNodeId;
    const relation = this.linkingRelation;
    this.linkingFromNodeId = null;
    if (!sourceId || sourceId === targetId) return;
    await this.linkNodes(sourceId, targetId, relation);
  }

  requestAddNeuronForm(preferLinkedToSelected = false): void {
    this.addFormPreferLinked = preferLinkedToSelected;
    this.addFormRequestNonce += 1;
  }

  setLayerFilter(filter: LayerFilter): void {
    this.layerFilter = filter;
  }

  setCanvasSearch(query: string): void {
    this.canvasSearch = query;
  }

  replayTracePulses(): void {
    if (!this.lastRecallTrace) return;
    const ids = this.lastRecallTrace.hits.map((h) => h.id);
    const edgeKeys = this.lastRecallTrace.edges.map((e) => `${e.sourceId}->${e.targetId}`);
    this.highlightedNodeIds = ids;
    this.highlightedEdgeKeys = edgeKeys;
    this.emitPulsesForRecall(ids, edgeKeys);
    this.requestFocusNodes(ids);
  }

  requestFocusNodes(ids: string[]): void {
    if (ids.length === 0) return;
    this.focusTargetIds = ids;
    this.focusNodesNonce += 1;
  }

  clearRecallHighlight(): void {
    this.highlightedNodeIds = [];
    this.highlightedEdgeKeys = [];
    this.lastRecallTrace = null;
    this.recallError = '';
    this.recallStatusKind = 'idle';
    this.lastRecallQuery = '';
    this.lastRecallSummary = '';
  }

  async getNodeRevisions(nodeId: string): Promise<NodeRevisionRecord[]> {
    if (!this.isBackendConnected) return [];
    const { invoke } = await import('@tauri-apps/api/core');
    return invoke<NodeRevisionRecord[]>('get_node_revisions', { nodeId });
  }

  async createNode(input: CreateNodeInput): Promise<MemoryNode> {
    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      const result = await invoke<CommitNodeResult>('commit_memory_node', { input });
      if (result.potentialContradictions.length > 0) {
        this.contradictionNodeIds = Array.from(
          new Set([...this.contradictionNodeIds, result.node.id, ...result.potentialContradictions])
        );
        this.latestContradictionFlags = result.contradictionFlags ?? [];
      }
      const linked = result.linkedNodes ?? [];
      this.lastCommitSummary =
        linked.length > 0
          ? `Создано «${result.node.title}» · связей: ${linked.length} (${linked
              .map((l) => `${l.title} [${l.relation}]`)
              .slice(0, 2)
              .join(', ')})`
          : `Создан нейрон «${result.node.title}»`;
      await this.refreshFromTauri();
      void this.refreshBrainHealth();
      this.selectedNodeId = result.node.id;
      for (const edge of result.createdEdges) {
        this.spawnPulse(edge.sourceId, edge.targetId, edge.weight);
      }
      return result.node;
    }

    const now = Date.now();
    const id = `node-${crypto.randomUUID().slice(0, 8)}`;
    const newNode: MemoryNode = {
      id,
      title: input.title.trim() || 'Новый нейрон',
      content: input.content.trim(),
      nodeType: input.nodeType,
      pinned: input.pinned ?? input.nodeType === 'core',
      strength: input.nodeType === 'core' ? 14 : 6,
      retention: 1.0,
      accessCount: 1,
      tokenEstimate: estimateTokens(`${input.title} ${input.content}`),
      createdAt: now,
      lastAccessedAt: now,
      updatedAt: now,
    };

    this.nodes = [...this.nodes, newNode];
    this.baseRetentions.set(newNode.id, newNode.retention);
    this.selectedNodeId = newNode.id;
    return newNode;
  }

  async updateNode(id: string, patch: UpdateNodeInput): Promise<void> {
    const now = Date.now();
    this.nodes = this.nodes.map((node) => {
      if (node.id !== id) return node;
      const nextTitle = patch.title !== undefined ? patch.title : node.title;
      const nextContent = patch.content !== undefined ? patch.content : node.content;
      const nextType: NodeType = patch.nodeType !== undefined ? patch.nodeType : node.nodeType;
      const nextPinned = patch.pinned !== undefined ? patch.pinned : node.pinned;

      return {
        ...node,
        title: nextTitle,
        content: nextContent,
        nodeType: nextType,
        pinned: nextPinned,
        retention: nextPinned ? 1.0 : node.retention,
        tokenEstimate: estimateTokens(`${nextTitle} ${nextContent}`),
        updatedAt: now,
      };
    });

    if (patch.pinned) {
      this.baseRetentions.set(id, 1.0);
    }

    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      await invoke('update_memory_node', { id, patch });
    }
  }

  async deleteNode(id: string): Promise<void> {
    this.nodes = this.nodes.filter((n) => n.id !== id);
    this.edges = this.edges.filter((e) => e.sourceId !== id && e.targetId !== id);
    this.highlightedNodeIds = this.highlightedNodeIds.filter((nid) => nid !== id);
    this.contradictionNodeIds = this.contradictionNodeIds.filter((nid) => nid !== id);
    this.baseRetentions.delete(id);

    if (this.selectedNodeId === id) {
      this.selectedNodeId = this.nodes[0]?.id ?? null;
    }

    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      await invoke('delete_memory_node', { id });
      void this.refreshBrainHealth();
    }
  }

  async reinforceNode(id: string): Promise<void> {
    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      await invoke('reinforce_memory', { nodeIds: [id], boost: 2.5 });
      await this.refreshFromTauri();
      this.emitPulsesForNodes([id]);
      return;
    }

    const now = Date.now();
    this.nodes = this.nodes.map((node) => {
      if (node.id !== id) return node;
      return {
        ...node,
        strength: Math.min(30, node.strength + 2.5),
        retention: 1.0,
        nodeType: node.nodeType === 'archive' ? 'semantic' : node.nodeType,
        accessCount: node.accessCount + 1,
        lastAccessedAt: now,
        updatedAt: now,
      };
    });
    this.baseRetentions.set(id, 1.0);
    this.emitPulsesForNodes([id]);
  }

  async unlinkEdge(sourceId: string, targetId: string, relation: EdgeRelation): Promise<void> {
    this.edges = this.edges.filter(
      (e) => !(e.sourceId === sourceId && e.targetId === targetId && e.relation === relation)
    );
    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      await invoke('unlink_memory_nodes', { sourceId, targetId, relation });
      void this.refreshBrainHealth();
    }
  }

  async linkNodes(
    sourceId: string,
    targetId: string,
    relation: EdgeRelation = 'relates_to'
  ): Promise<void> {
    if (sourceId === targetId) return;
    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      await invoke('link_memory_nodes', { sourceId, targetId, relation });
      await this.refreshFromTauri();
      void this.refreshBrainHealth();
      this.spawnPulse(sourceId, targetId, 0.9);
      return;
    }

    const now = Date.now();
    this.edges = [
      ...this.edges,
      {
        sourceId,
        targetId,
        relation,
        weight: 0.65,
        fireCount: 1,
        lastFiredAt: now,
      },
    ];
    this.spawnPulse(sourceId, targetId, 0.9);
  }

  async recallThoughts(query: string): Promise<RecallResult> {
    const cleaned = query.trim();
    if (!cleaned) {
      this.highlightedNodeIds = [];
      this.highlightedEdgeKeys = [];
      this.lastRecallTrace = null;
      this.recallError = '';
      this.lastRecallQuery = '';
      this.recallStatusKind = 'empty';
      this.lastRecallSummary = 'Введите запрос, тему или тег для поиска ассоциаций';
      return {
        query: '',
        matchedNodeIds: [],
        activatedEdgeKeys: [],
        estimatedTokensSaved: 0,
      };
    }

    this.isRecalling = true;
    this.recallError = '';
    this.recallStatusKind = 'loading';
    this.lastRecallQuery = cleaned;
    this.lastRecallSummary = 'Поиск ассоциаций в графе памяти...';

    try {
      if (this.isBackendConnected) {
        const { invoke } = await import('@tauri-apps/api/core');
        const result = await invoke<RecallResult>('recall_memory', {
          query: cleaned,
          limit: 4,
          minRetention: 0.05,
          focus: this.recallFocus.trim() || null,
        });

        await this.refreshFromTauri();

        if (result.matchedNodeIds.length === 0) {
          this.highlightedNodeIds = [];
          this.highlightedEdgeKeys = [];
          this.lastRecallTrace = null;
          this.recallStatusKind = 'empty';
          this.lastRecallSummary = `По запросу «${cleaned}» ничего не найдено`;
          return result;
        }

        const matchedSet = new Set(result.matchedNodeIds);
        if (
          this.layerFilter !== 'all' &&
          this.nodes.some((n) => matchedSet.has(n.id) && n.nodeType !== this.layerFilter)
        ) {
          this.layerFilter = 'all';
        }

        this.highlightedNodeIds = result.matchedNodeIds;
        this.highlightedEdgeKeys = result.activatedEdgeKeys;
        if (result.matchedNodeIds[0]) {
          this.selectedNodeId = result.matchedNodeIds[0];
        }

        const traceHits: RecallTraceHit[] | undefined = result.hits?.map((h) => ({
          id: h.node.id,
          title: h.node.title,
          nodeType: h.node.nodeType,
          hop: h.hop,
          score: h.score,
        }));
        this.recordTrace(
          cleaned,
          'ui',
          result.matchedNodeIds,
          result.activatedEdgeKeys,
          result.estimatedTokensSaved,
          traceHits
        );
        this.emitPulsesForRecall(result.matchedNodeIds, result.activatedEdgeKeys);
        this.requestFocusNodes(result.matchedNodeIds);

        const edgePart =
          result.activatedEdgeKeys.length > 0
            ? ` · связей: ${result.activatedEdgeKeys.length}`
            : '';
        this.recallStatusKind = 'success';
        this.lastRecallSummary = `Активировано нейронов: ${result.matchedNodeIds.length}${edgePart} · экономия ~${result.estimatedTokensSaved} ток.`;
        return result;
      }

      const lower = cleaned.toLowerCase();
      const matched = this.nodes.filter(
        (n) => n.title.toLowerCase().includes(lower) || n.content.toLowerCase().includes(lower)
      );
      const matchedIds = matched.slice(0, 4).map((n) => n.id);
      if (matchedIds.length === 0) {
        this.highlightedNodeIds = [];
        this.highlightedEdgeKeys = [];
        this.lastRecallTrace = null;
        this.recallStatusKind = 'empty';
        this.lastRecallSummary = `По запросу «${cleaned}» ничего не найдено`;
        return {
          query: cleaned,
          matchedNodeIds: [],
          activatedEdgeKeys: [],
          estimatedTokensSaved: 0,
        };
      }

      const matchedSet = new Set(matchedIds);
      if (
        this.layerFilter !== 'all' &&
        this.nodes.some((n) => matchedSet.has(n.id) && n.nodeType !== this.layerFilter)
      ) {
        this.layerFilter = 'all';
      }

      this.highlightedNodeIds = matchedIds;
      if (matchedIds[0]) this.selectedNodeId = matchedIds[0];
      const activatedEdgeKeys = this.emitPulsesForNodes(matchedIds);
      this.highlightedEdgeKeys = activatedEdgeKeys;
      const saved = matched.slice(0, 4).reduce((acc, n) => acc + n.tokenEstimate, 0);
      this.tokensSaved += saved;
      this.recallsCount += 1;
      this.recordTrace(cleaned, 'ui', matchedIds, activatedEdgeKeys, saved);
      this.requestFocusNodes(matchedIds);

      const edgePart =
        activatedEdgeKeys.length > 0 ? ` · связей: ${activatedEdgeKeys.length}` : '';
      this.recallStatusKind = 'success';
      this.lastRecallSummary = `Активировано нейронов: ${matchedIds.length}${edgePart} · экономия ~${saved} ток.`;

      return {
        query: cleaned,
        matchedNodeIds: matchedIds,
        activatedEdgeKeys,
        estimatedTokensSaved: saved,
      };
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      this.recallError = msg || 'Не удалось выполнить поиск памяти';
      this.recallStatusKind = 'error';
      this.lastRecallSummary = `Ошибка Recall: ${this.recallError}`;
      this.highlightedNodeIds = [];
      this.highlightedEdgeKeys = [];
      this.lastRecallTrace = null;
      return {
        query: cleaned,
        matchedNodeIds: [],
        activatedEdgeKeys: [],
        estimatedTokensSaved: 0,
      };
    } finally {
      this.isRecalling = false;
    }
  }

  async setIdleDays(days: number): Promise<void> {
    const clamped = Math.max(0, Math.min(90, days));
    this.idleDaysSimulation = clamped;

    if (this.isBackendConnected) {
      const { invoke } = await import('@tauri-apps/api/core');
      const updated = await invoke<MemoryNode[]>('simulate_forgetting', { idleDays: clamped });
      this.nodes = updated;
      void this.refreshBrainHealth();
      return;
    }

    this.nodes = this.nodes.map((node) => {
      if (node.pinned) return { ...node, retention: 1.0 };
      const base = this.baseRetentions.get(node.id) ?? node.retention;
      const decay = Math.exp(-clamped / Math.max(1.5, node.strength));
      return {
        ...node,
        retention: Math.max(0.05, Math.min(1.0, Number((base * decay).toFixed(3)))),
      };
    });
  }

  async runSleepPhase(): Promise<SleepReport> {
    this.isSleeping = true;
    try {
      if (this.isBackendConnected) {
        const { invoke } = await import('@tauri-apps/api/core');
        const report = await invoke<SleepReport>('run_sleep_consolidation');
        await this.refreshFromTauri();
        await this.refreshBrainHealth();
        this.lastSleepAt = Date.now();
        this.lastSleepReport = report;
        return report;
      }

      let archivedNodes = 0;
      let tokensSavedEstimate = 0;
      const now = Date.now();
      this.nodes = this.nodes.map((node) => {
        if (!node.pinned && node.retention < ARCHIVE_RETENTION_THRESHOLD && node.nodeType !== 'archive') {
          archivedNodes += 1;
          tokensSavedEstimate += node.tokenEstimate;
          return { ...node, nodeType: 'archive', updatedAt: now };
        }
        return node;
      });
      const report: SleepReport = {
        mergedDuplicates: 0,
        archivedNodes,
        decayedEdges: 0,
        prunedEdges: 0,
        relinkedEdges: 0,
        tokensSavedEstimate,
        durationMs: 1,
      };
      this.lastSleepAt = Date.now();
      this.lastSleepReport = report;
      return report;
    } finally {
      this.isSleeping = false;
    }
  }

  async refreshMcpStatus(): Promise<void> {
    if (!this.isBackendConnected) return;
    const { invoke } = await import('@tauri-apps/api/core');
    this.mcpSummary = await invoke<McpInstallSummary>('get_mcp_install_status');
  }

  async installMcpClient(clientId: string): Promise<McpClientStatus | null> {
    if (!this.isBackendConnected) return null;
    const { invoke } = await import('@tauri-apps/api/core');
    const updated = await invoke<McpClientStatus>('install_mcp_client', { clientId });
    await this.refreshMcpStatus();
    return updated;
  }

  async uninstallMcpClient(clientId: string): Promise<McpClientStatus | null> {
    if (!this.isBackendConnected) return null;
    const { invoke } = await import('@tauri-apps/api/core');
    const updated = await invoke<McpClientStatus>('uninstall_mcp_client', { clientId });
    await this.refreshMcpStatus();
    return updated;
  }

  async installAllMcpClients(): Promise<void> {
    if (!this.isBackendConnected) return;
    const { invoke } = await import('@tauri-apps/api/core');
    await invoke<McpClientStatus[]>('install_all_mcp_clients');
    await this.refreshMcpStatus();
  }

  async refreshCartridges(): Promise<void> {
    if (!this.isBackendConnected) return;
    const { invoke } = await import('@tauri-apps/api/core');
    this.cartridgeRegistry = await invoke<CartridgeRegistrySummary>('list_brain_cartridges');
  }

  async bindCartridgeProject(cartridgePath: string, projectPath: string | null): Promise<void> {
    if (!this.isBackendConnected) return;
    const { invoke } = await import('@tauri-apps/api/core');
    this.cartridgeRegistry = await invoke<CartridgeRegistrySummary>('bind_cartridge_project', {
      cartridgePath,
      projectPath,
    });
    await this.refreshMcpStatus();
    this.cartridgeStatus = projectPath
      ? `Привязана папка: ${projectPath.split(/[\\/]/).pop() ?? projectPath}`
      : 'Привязка папки снята';
  }

  async refreshCartridgeTemplates(): Promise<void> {
    if (!this.isBackendConnected) {
      this.cartridgeTemplates = FALLBACK_TEMPLATES;
      return;
    }
    try {
      const { invoke } = await import('@tauri-apps/api/core');
      this.cartridgeTemplates = await invoke<CartridgeTemplateInfo[]>('list_cartridge_templates');
    } catch {
      this.cartridgeTemplates = FALLBACK_TEMPLATES;
    }
  }

  async createCartridge(
    name: string,
    seedStarter = false,
    templateId?: string
  ): Promise<void> {
    if (!this.isBackendConnected) {
      const cleanName = name.trim() || 'project-brain';
      this.activeBrainName = cleanName.endsWith('.brain') ? cleanName : `${cleanName}.brain`;
      const useDemo = templateId === 'demo' || (!templateId && seedStarter);
      this.nodes = useDemo ? createPreviewSeedData().nodes : [];
      this.edges = useDemo ? createPreviewSeedData().edges : [];
      this.tokensSaved = 0;
      this.recallsCount = 0;
      this.resetTransientUiState(this.nodes[0]?.id ?? null);
      this.cartridgeStatus = `Создан картридж: ${this.activeBrainName}`;
      return;
    }
    const { invoke } = await import('@tauri-apps/api/core');
    const snapshot = await invoke<GraphSnapshot>('create_brain_cartridge', {
      name,
      seedStarter,
      templateId: templateId ?? null,
    });
    this.resetTransientUiState(snapshot.nodes[0]?.id ?? null);
    this.applySnapshot(snapshot);
    await Promise.all([this.refreshCartridges(), this.refreshBrainHealth()]);
    this.cartridgeStatus = `Создан картридж: ${this.activeBrainName}`;
  }

  async switchCartridge(path: string): Promise<void> {
    if (!this.isBackendConnected) return;
    const { invoke } = await import('@tauri-apps/api/core');
    const snapshot = await invoke<GraphSnapshot>('switch_brain_cartridge', { path });
    this.resetTransientUiState(snapshot.nodes[0]?.id ?? null);
    this.applySnapshot(snapshot);
    await Promise.all([this.refreshCartridges(), this.refreshBrainHealth()]);
    this.cartridgeStatus = `Активен: ${this.activeBrainName}`;
  }

  async refreshBrainHealth(): Promise<void> {
    if (!this.isBackendConnected) {
      const active = this.nodes.filter((n) => n.nodeType !== 'archive').length;
      const archived = this.nodes.filter((n) => n.nodeType === 'archive').length;
      const pinned = this.nodes.filter((n) => n.pinned).length;
      const atRisk = this.nodes.filter(
        (n) => !n.pinned && n.nodeType !== 'core' && n.nodeType !== 'archive' && n.retention < AT_RISK_RETENTION_THRESHOLD
      ).length;
      const avg =
        this.nodes.length > 0
          ? this.nodes.reduce((acc, n) => acc + n.retention, 0) / this.nodes.length
          : 0;
      this.brainHealth = {
        totalNodes: this.nodes.length,
        activeNodes: active,
        archivedNodes: archived,
        pinnedNodes: pinned,
        atRiskNodes: atRisk,
        contradictionEdges: this.edges.filter((e) => e.relation === 'contradicts').length,
        contradictionNodes: this.conflictNodeSet.size,
        groundedNodes: this.nodes.filter((n) => Boolean(n.filePath)).length,
        staleFilesCount: 0,
        missingFilesCount: 0,
        staleFiles: [],
        tokensSaved: this.tokensSaved,
        recallsCount: this.recallsCount,
        avgRetention: avg,
        snapshotsCount: this.snapshots.length,
        projectPath: this.cartridgeRegistry?.activeProjectPath ?? null,
      };
      return;
    }
    const { invoke } = await import('@tauri-apps/api/core');
    const [health, snaps] = await Promise.all([
      invoke<BrainHealthReport>('get_brain_health'),
      invoke<BrainSnapshotInfo[]>('list_brain_snapshots'),
    ]);
    this.brainHealth = health;
    this.snapshots = snaps;
  }

  async verifyNodeFile(nodeId: string): Promise<void> {
    if (!this.isBackendConnected) return;
    const { invoke } = await import('@tauri-apps/api/core');
    await invoke<MemoryNode>('verify_node_file', { nodeId });
    await Promise.all([this.refreshFromTauri(), this.refreshBrainHealth()]);
  }

  async createSnapshot(reason = 'manual'): Promise<BrainSnapshotInfo | null> {
    if (!this.isBackendConnected) return null;
    const { invoke } = await import('@tauri-apps/api/core');
    const created = await invoke<BrainSnapshotInfo>('create_brain_snapshot', { reason });
    await this.refreshBrainHealth();
    this.cartridgeStatus = `Создан снимок (${created.nodeCount} узл.)`;
    return created;
  }

  async restoreSnapshot(snapshotPath: string): Promise<void> {
    if (!this.isBackendConnected) return;
    const { invoke } = await import('@tauri-apps/api/core');
    const res = await invoke<RestoreSnapshotResult>('restore_brain_snapshot', { snapshotPath });
    this.resetTransientUiState(res.snapshot.nodes[0]?.id ?? null);
    this.applySnapshot(res.snapshot);
    await Promise.all([this.refreshCartridges(), this.refreshBrainHealth()]);
    this.cartridgeStatus = `Откат к снимку (${res.restoredSnapshot.nodeCount} узл.)`;
  }

  async scanProjectStructure(folderPath?: string): Promise<ProjectScanReport | null> {
    if (!this.isBackendConnected) {
      this.cartridgeStatus = 'Сканер проекта доступен в Tauri-приложении';
      return null;
    }
    let resolvedFolder = folderPath?.trim() || '';
    if (!resolvedFolder) {
      const { open } = await import('@tauri-apps/plugin-dialog');
      const selected = await open({
        directory: true,
        multiple: false,
        defaultPath: this.cartridgeRegistry?.activeProjectPath ?? undefined,
        title: 'Выберите корень проекта для создания паспорта в CortexGraph',
      });
      if (!selected || Array.isArray(selected)) return null;
      resolvedFolder = selected;
    }

    this.isScanningProject = true;
    try {
      const { invoke } = await import('@tauri-apps/api/core');
      const report = await invoke<ProjectScanReport>('scan_project_structure', {
        folderPath: resolvedFolder,
        commitToBrain: true,
      });
      this.lastScanReport = report;
      await Promise.all([
        this.refreshFromTauri(),
        this.refreshCartridges(),
        this.refreshBrainHealth(),
      ]);
      const touched = report.committedNodeIds.length + report.updatedNodeIds.length;
      this.cartridgeStatus = `Паспорт проекта: ${report.projectName} (узлов: ${touched})`;
      this.requestCameraReset();
      return report;
    } finally {
      this.isScanningProject = false;
    }
  }

  async resetActiveBrain(seedStarter = false): Promise<void> {
    if (!this.isBackendConnected) {
      this.nodes = seedStarter ? createPreviewSeedData().nodes : [];
      this.edges = seedStarter ? createPreviewSeedData().edges : [];
      this.tokensSaved = 0;
      this.recallsCount = 0;
      this.resetTransientUiState(this.nodes[0]?.id ?? null);
      this.cartridgeStatus = seedStarter ? 'Сброшен к стартовому графу' : 'Мозг очищен';
      return;
    }
    const { invoke } = await import('@tauri-apps/api/core');
    const snapshot = await invoke<GraphSnapshot>('reset_active_brain', { seedStarter });
    this.resetTransientUiState(snapshot.nodes[0]?.id ?? null);
    this.applySnapshot(snapshot);
    await this.refreshCartridges();
    this.cartridgeStatus = seedStarter ? 'Сброшен к стартовому графу' : 'Мозг очищен';
  }

  async exportCartridge(): Promise<void> {
    if (!this.isBackendConnected) {
      this.cartridgeStatus = 'Экспорт доступен в Tauri-приложении';
      return;
    }
    const { save } = await import('@tauri-apps/plugin-dialog');
    const { invoke } = await import('@tauri-apps/api/core');
    const targetPath = await save({
      defaultPath: this.activeBrainName || 'cortex-backup.brain',
      filters: [{ name: 'CortexGraph Brain', extensions: ['brain'] }],
    });
    if (!targetPath) return;

    await invoke<string>('export_brain_cartridge', { targetPath });
    await this.refreshCartridges();
    this.cartridgeStatus = `Экспортировано: ${targetPath.split(/[\\/]/).pop() ?? targetPath}`;
  }

  async importCartridge(): Promise<void> {
    if (!this.isBackendConnected) {
      this.cartridgeStatus = 'Импорт доступен в Tauri-приложении';
      return;
    }
    const { open } = await import('@tauri-apps/plugin-dialog');
    const { invoke } = await import('@tauri-apps/api/core');
    const selected = await open({
      multiple: false,
      filters: [{ name: 'CortexGraph Brain', extensions: ['brain', 'sqlite', 'db'] }],
    });
    if (!selected || Array.isArray(selected)) return;

    const snapshot = await invoke<GraphSnapshot>('import_brain_cartridge', {
      sourcePath: selected,
    });
    this.resetTransientUiState(snapshot.nodes[0]?.id ?? null);
    this.applySnapshot(snapshot);
    await this.refreshCartridges();
    this.cartridgeStatus = `Загружен картридж: ${this.activeBrainName}`;
  }

  requestCameraReset(): void {
    this.cameraResetNonce += 1;
  }

  openCartridgesModal(): void {
    this.showCartridgeModal = true;
  }

  closeCartridgesModal(): void {
    this.showCartridgeModal = false;
  }

  openMcpModal(): void {
    this.showMcpModal = true;
  }

  closeMcpModal(): void {
    this.showMcpModal = false;
  }

  openHealthModal(): void {
    this.showHealthModal = true;
    void this.refreshBrainHealth();
  }

  closeHealthModal(): void {
    this.showHealthModal = false;
  }

  toggleCommandPalette(force?: boolean): void {
    this.showCommandPalette = force ?? !this.showCommandPalette;
  }

  resolveWikilink(target: string): MemoryNode | null {
    const clean = target.split('|')[0]?.split('#')[0]?.trim().toLowerCase() ?? '';
    if (!clean) return null;
    const baseName = clean.split('/').pop() ?? clean;
    return (
      this.nodes.find((n) => n.id.toLowerCase() === clean) ??
      this.nodes.find((n) => n.title.trim().toLowerCase() === clean) ??
      this.nodes.find((n) => n.title.trim().toLowerCase() === baseName) ??
      this.nodes.find((n) => n.title.trim().toLowerCase().includes(baseName)) ??
      null
    );
  }

  async importObsidianVault(): Promise<ObsidianImportReport | null> {
    if (!this.isBackendConnected) {
      this.cartridgeStatus = 'Импорт Obsidian доступен в Tauri-приложении';
      return null;
    }
    const { open } = await import('@tauri-apps/plugin-dialog');
    const { invoke } = await import('@tauri-apps/api/core');
    const selected = await open({
      directory: true,
      multiple: false,
      title: 'Выберите папку Obsidian Vault (.md) для импорта',
    });
    if (!selected || Array.isArray(selected)) return null;

    const result = await invoke<ObsidianImportResult>('import_obsidian_vault', {
      folderPath: selected,
    });
    this.applySnapshot(result.snapshot);
    this.lastObsidianImportReport = result.report;
    await this.refreshCartridges();
    this.cartridgeStatus = `Импортировано ${result.report.importedNodes} заметок, создано ${result.report.createdLinks} связей`;
    this.requestCameraReset();
    return result.report;
  }

  pruneExpiredPulses(now: number): void {
    if (this.pulses.length === 0) return;
    const next = this.pulses
      .map((p) => ({
        ...p,
        progress: Math.min(1, (now - p.createdAt) / 950),
      }))
      .filter((p) => p.progress < 1);

    if (next.length !== this.pulses.length || next.length > 0) {
      this.pulses = next;
    }
  }

  private emitPulsesForRecall(nodeIds: string[], edgeKeys: string[]): void {
    if (edgeKeys.length === 0) {
      this.emitPulsesForNodes(nodeIds);
      return;
    }
    const edgeWeightMap = new Map<string, number>();
    for (const edge of this.edges) {
      edgeWeightMap.set(`${edge.sourceId}->${edge.targetId}`, edge.weight);
      edgeWeightMap.set(`${edge.targetId}->${edge.sourceId}`, edge.weight);
    }
    const seenPairs = new Set<string>();
    for (const key of edgeKeys) {
      const [src, dst] = key.split('->');
      if (!src || !dst || seenPairs.has(key)) continue;
      seenPairs.add(key);
      this.spawnPulse(src, dst, edgeWeightMap.get(key) ?? 0.78);
    }
    if (seenPairs.size === 0) {
      this.emitPulsesForNodes(nodeIds);
    }
  }

  private emitPulsesForNodes(nodeIds: string[]): string[] {
    const idSet = new Set(nodeIds);
    const activated: string[] = [];

    for (const edge of this.edges) {
      if (idSet.has(edge.sourceId) || idSet.has(edge.targetId)) {
        const fromId = idSet.has(edge.sourceId) ? edge.sourceId : edge.targetId;
        const toId = fromId === edge.sourceId ? edge.targetId : edge.sourceId;
        this.spawnPulse(fromId, toId, edge.weight);
        activated.push(`${edge.sourceId}->${edge.targetId}`);
      }
    }
    return activated;
  }

  private spawnPulse(sourceId: string, targetId: string, intensity: number): void {
    const pulse: SynapsePulse = {
      id: `pulse-${crypto.randomUUID().slice(0, 8)}`,
      sourceId,
      targetId,
      progress: 0,
      intensity: Math.max(0.3, Math.min(1, intensity)),
      createdAt: performance.now(),
    };
    this.pulses = [...this.pulses.slice(-36), pulse];
  }
}

export const brainStore = new BrainStore();
