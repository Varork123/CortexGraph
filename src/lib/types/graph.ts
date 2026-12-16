export type NodeType = 'core' | 'semantic' | 'episodic' | 'archive';

export type LayerFilter = 'all' | NodeType;

export type EdgeRelation = 'relates_to' | 'depends_on' | 'contradicts' | 'derived_from';

export interface MemoryNode {
  id: string;
  title: string;
  content: string;
  nodeType: NodeType;
  pinned: boolean;
  strength: number;
  retention: number;
  accessCount: number;
  tokenEstimate: number;
  createdAt: number;
  lastAccessedAt: number;
  updatedAt: number;
}

export interface MemoryEdge {
  sourceId: string;
  targetId: string;
  relation: EdgeRelation;
  weight: number;
  fireCount: number;
  lastFiredAt: number;
}

export interface NodeRevisionRecord {
  id: string;
  nodeId: string;
  supersededById: string;
  reason: string;
  previousTitle: string;
  previousContent: string;
  createdAt: number;
}

export interface ContradictionFlag {
  existingNodeId: string;
  existingTitle: string;
  reason: string;
  severity: string;
  similarity: number;
}

export interface GraphNodeSim {
  id: string;
  x: number;
  y: number;
  vx: number;
  vy: number;
  radius: number;
  activation: number;
}

export interface SynapsePulse {
  id: string;
  sourceId: string;
  targetId: string;
  progress: number;
  intensity: number;
  createdAt: number;
}

export interface RoiMetrics {
  tokensSaved: number;
  recallsCount: number;
  ramUsageMb: number;
  activeNodes: number;
  archivedNodes: number;
  avgRetention: number;
  idleDaysSimulation: number;
  lastSleepAt: number | null;
}

export interface SleepReport {
  mergedDuplicates: number;
  archivedNodes: number;
  decayedEdges: number;
  prunedEdges: number;
  relinkedEdges: number;
  tokensSavedEstimate: number;
  durationMs: number;
}

export interface RecallTraceHit {
  id: string;
  title: string;
  nodeType: NodeType;
  hop: number;
  score: number;
}

export interface RecallTraceEdge {
  sourceId: string;
  targetId: string;
  sourceTitle: string;
  targetTitle: string;
  relation: EdgeRelation;
  weight: number;
}

export interface RecallTrace {
  query: string;
  source: 'ui' | 'mcp';
  timestamp: number;
  estimatedTokensSaved: number;
  hits: RecallTraceHit[];
  edges: RecallTraceEdge[];
}

export interface RecallResult {
  query: string;
  matchedNodeIds: string[];
  activatedEdgeKeys: string[];
  estimatedTokensSaved: number;
  hits?: Array<{
    node: MemoryNode;
    score: number;
    hop: number;
  }>;
}

export interface CreateNodeInput {
  title: string;
  content: string;
  nodeType: NodeType;
  pinned?: boolean;
  linkToId?: string;
  relation?: EdgeRelation;
}

export interface UpdateNodeInput {
  title?: string;
  content?: string;
  nodeType?: NodeType;
  pinned?: boolean;
}

export interface GraphSnapshot {
  nodes: MemoryNode[];
  edges: MemoryEdge[];
  tokensSaved: number;
  recallsCount: number;
  ramUsageMb: number;
  activeBrainPath?: string;
  activeBrainName?: string;
}

export interface McpClientStatus {
  id: string;
  name: string;
  configPath: string;
  configExists: boolean;
  installed: boolean;
  upToDate: boolean;
  snippetJson: string;
}

export interface McpInstallSummary {
  binaryPath: string;
  clients: McpClientStatus[];
}

export interface CartridgeProfileInfo {
  path: string;
  name: string;
  exists: boolean;
  sizeBytes: number;
  nodeCount: number;
  isActive: boolean;
  isDefault: boolean;
}

export interface CartridgeRegistrySummary {
  activePath: string;
  activeName: string;
  defaultPath: string;
  cartridgesDir: string;
  cartridges: CartridgeProfileInfo[];
}
