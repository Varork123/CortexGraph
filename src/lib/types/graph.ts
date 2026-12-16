export type NodeType = 'core' | 'semantic' | 'episodic' | 'archive';

export type LayerFilter = 'all' | NodeType | 'conflicts' | 'at_risk' | 'stale';

export type EdgeRelation =
  | 'relates_to'
  | 'part_of'
  | 'depends_on'
  | 'fixes'
  | 'contradicts'
  | 'derived_from';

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
  filePath?: string | null;
  fileHash?: string | null;
  sourceKind?: string;
  confidence?: number;
  tags?: string;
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

export interface LinkedNodeSummary {
  id: string;
  title: string;
  nodeType: NodeType;
  relation: EdgeRelation;
  weight: number;
  similarity: number;
  reason: string;
}

export interface AgentActivityEvent {
  id: string;
  kind: 'recall' | 'commit' | 'reinforce' | 'contradiction';
  title: string;
  detail: string;
  timestamp: number;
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
  snapshotId?: string | null;
  snapshotPath?: string | null;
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
    staleStatus?: string | null;
  }>;
}

export interface CreateNodeInput {
  title: string;
  content: string;
  nodeType: NodeType;
  pinned?: boolean;
  linkToId?: string;
  relation?: EdgeRelation;
  filePath?: string;
  tags?: string;
  sourceKind?: string;
  confidence?: number;
}

export interface UpdateNodeInput {
  title?: string;
  content?: string;
  nodeType?: NodeType;
  pinned?: boolean;
  filePath?: string;
  tags?: string;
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
  clientDirExists: boolean;
  installed: boolean;
  upToDate: boolean;
  connected: boolean;
  configuredCommand?: string | null;
  configuredBinaryExists: boolean;
  configuredIsDebug: boolean;
  hasMcpStdioArg: boolean;
  createdFromScratch: boolean;
  snippetJson: string;
}

export interface McpInstallSummary {
  binaryPath: string;
  isDebugBinary: boolean;
  releaseBinaryAvailable: boolean;
  activeBrainPath: string;
  activeProjectPath?: string | null;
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
  projectPath?: string | null;
}

export interface CartridgeRegistrySummary {
  activePath: string;
  activeName: string;
  activeProjectPath?: string | null;
  defaultPath: string;
  cartridgesDir: string;
  cartridges: CartridgeProfileInfo[];
}

export interface ObsidianImportReport {
  importedNodes: number;
  skippedNodes: number;
  createdLinks: number;
  totalFiles: number;
  durationMs: number;
}

export interface ObsidianImportResult {
  report: ObsidianImportReport;
  snapshot: GraphSnapshot;
}

export interface UiPreferences {
  onboardingCompleted: boolean;
}

export interface StaleFileEntry {
  nodeId: string;
  nodeTitle: string;
  nodeType: NodeType;
  filePath: string;
  status: 'stale' | 'missing' | string;
  storedHash?: string | null;
  currentHash?: string | null;
}

export interface BrainHealthReport {
  totalNodes: number;
  activeNodes: number;
  archivedNodes: number;
  pinnedNodes: number;
  atRiskNodes: number;
  contradictionEdges: number;
  contradictionNodes: number;
  groundedNodes: number;
  staleFilesCount: number;
  missingFilesCount: number;
  staleFiles: StaleFileEntry[];
  tokensSaved: number;
  recallsCount: number;
  avgRetention: number;
  snapshotsCount: number;
  projectPath?: string | null;
}

export interface BrainSnapshotInfo {
  id: string;
  path: string;
  brainName: string;
  reason: string;
  createdAt: number;
  sizeBytes: number;
  nodeCount: number;
}

export interface RestoreSnapshotResult {
  restoredSnapshot: BrainSnapshotInfo;
  snapshot: GraphSnapshot;
}

export interface LanguageStat {
  language: string;
  files: number;
}

export interface ProjectZoneSummary {
  path: string;
  role: string;
  fileCount: number;
  primaryLanguage: string;
  sampleFile?: string | null;
}

export interface ProjectScanReport {
  projectName: string;
  rootPath: string;
  languages: LanguageStat[];
  frameworks: string[];
  manifests: string[];
  entryPoints: string[];
  keyZones: ProjectZoneSummary[];
  totalFilesScanned: number;
  ignoredDirsSkipped: number;
  committedNodeIds: string[];
  updatedNodeIds: string[];
  passportMarkdown: string;
}

export interface CartridgeTemplateInfo {
  id: string;
  title: string;
  description: string;
  badge: string;
  previewNodes: number;
}
