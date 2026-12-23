// "edit" and "values" are frontend-only views backed by a source preview. The backend preview
// command only understands "rendered" | "source", so api.ts maps both to "source".
export type PreviewMode = "rendered" | "source" | "edit" | "values";
export type PreviewState = "ready" | "blocked" | "missing" | "unsupported";
export type FileKind = "text" | "markdown" | "binary" | "directory" | "symlink" | "cloudPlaceholder" | "unsupported";

export interface EditSnapshotSummary {
  id: number;
  nodeId: number;
  projectId: number;
  path: string;
  origin: "manual" | "value" | "ai_suggestion" | "ai_session" | "restore" | "ai_app" | string;
  sessionId?: string | null;
  createdAt: string;
  status: string;
  bytes: number;
  blake3Before: string;
  blake3After?: string | null;
  restoredAt?: string | null;
}

export interface EditSnapshotRestoreResult {
  restoredSnapshotId: number;
  safetySnapshotId: number;
  nodeId: number;
  message: string;
}

/** A previous version kept by Start over › Keep Recovery that no file in Code Hangar's list leads to. */
export interface UnlinkedPreviousVersion {
  id: number;
  /** Where the file was when the version was saved. */
  path: string;
  createdAt: string;
  bytes: number;
  origin: string;
  /** fileNotFound: its project is back but nothing is at this place. projectNotListed: its project isn't in the list. */
  reason: "fileNotFound" | "projectNotListed" | string;
}

export interface UnlinkedPreviousVersionDeleted {
  id: number;
  path: string;
  /** The saved copy was already gone, so only the record was removed. */
  savedCopyWasMissing: boolean;
  message: string;
}

/** One project's previous versions of edited files (Settings). */
export interface ProjectVersionsEntry {
  projectId: number;
  name: string;
  path?: string | null;
  files: number;
  versions: number;
  /** Size of the files as they were saved; the saved copies use about this much. */
  bytes: number;
  oldestAt?: string | null;
  /** Files of this project with more than `hintAt` previous versions. */
  filesOverHint: number;
}

/** Every project's previous versions of edited files (Settings). */
export interface ProjectVersionsSummary {
  files: number;
  versions: number;
  bytes: number;
  filesOverHint: number;
  /** Past this many versions of one file, Code Hangar suggests cleaning up. */
  hintAt: number;
  projects: ProjectVersionsEntry[];
}

/** What a clean-up of previous versions did. Project files are never touched. */
export interface ProjectVersionsCleanup {
  removed: number;
  removedBytes: number;
  /** Chosen versions that stayed: in use, shared, or their saved copy couldn't be removed. */
  kept: number;
  message: string;
}

export interface FileEditPreview {
  nodeId: number;
  projectId: number;
  beforeHash: string;
  afterHash: string;
  addedLines: number;
  removedLines: number;
  hunks: SessionDiffHunk[];
  diffTruncated: boolean;
  validation: EditValidationSummary;
  gitContext: EditGitContext;
}

export interface EditValidationSummary {
  status: "passed" | "plain" | "warning" | string;
  label: string;
  note: string;
}

export interface EditGitContext {
  state: "clean" | "modified" | "staged" | "staged_and_modified" | "untracked" | "not_repository" | "unavailable" | string;
  label: string;
  note: string;
  otherChangedFiles: number;
}

export interface EditSnapshotComparison {
  currentHash: string;
  snapshotId: number;
  nodeId: number;
  addedLines: number;
  removedLines: number;
  hunks: SessionDiffHunk[];
  diffTruncated: boolean;
  alreadyCurrent: boolean;
}

export interface EditableValueSet {
  nodeId: number;
  path: string;
  format: "json" | "toml" | string;
  sourceHash: string;
  values: EditableValue[];
}

export interface EditableValue {
  id: string;
  path: string;
  label: string;
  kind: "string" | "number" | "boolean" | "color" | string;
  displayValue: string;
  rawValue: string;
  startByte: number;
  endByte: number;
}

export interface ValueEditRequest {
  valueId: string;
  expectedSourceHash: string;
  expectedRawValue: string;
  newValue: string;
}

export interface ValueEditResult {
  nodeId: number;
  snapshotId: number;
  sourceHash: string;
  value: EditableValue;
  message: string;
}

export interface CorrectionCheckItem {
  id: string;
  label: string;
  status: "passed" | "warning" | "failed" | "not_applicable" | string;
  detail: string;
}

export interface CorrectionStaticCheckReport {
  nodeId: number;
  projectId: number;
  path: string;
  status: "passed" | "warning" | "failed" | string;
  checks: CorrectionCheckItem[];
  checkedAt: string;
  executedProjectCode: false;
}

export interface ProjectCheckDefinition {
  id: string;
  label: string;
  commandLabel: string;
  manifestPath: string;
  fingerprint: string;
  approved: boolean;
  approvedAt?: string | null;
  /** Set when this command was approved before and no longer matches, so the app can say why it
   *  asks again instead of asking as if it had never been approved. */
  previousApprovalAt?: string | null;
  timeoutSeconds: number;
  memoryLimitMib: number;
  processLimit: number;
  riskDisclosure: string;
}

export interface ControlledCheckRun {
  projectId: number;
  nodeId: number;
  checkId: string;
  label: string;
  commandLabel: string;
  status: "passed" | "failed" | "timed_out" | string;
  exitCode?: number | null;
  durationMs: number;
  stdout: string;
  stderr: string;
  outputTruncated: boolean;
  rollbackSnapshotId?: number | null;
  rollbackAvailable: boolean;
  checkedAt: string;
  limitsSummary: string;
}

export interface AiRewriteProposal {
  proposalId: string;
  sessionId: string;
  nodeId: number;
  language: string;
  original: string;
  replacement: string;
  summary: string;
}

export interface AiSuggestionApplyResult {
  nodeId: number;
  snapshotId: number;
  sessionId: string;
  message: string;
}

export interface AiEditSessionSummary {
  sessionId: string;
  nodeId: number;
  projectId: number;
  path: string;
  firstSnapshotId: number;
  editCount: number;
  startedAt: string;
  lastEditAt: string;
}
export type ProjectScanState = "scanned" | "scanning" | "outdated";

export interface StartupStatus {
  state: "starting" | "ready" | "failed";
  message: string;
  elapsedMs: number;
  dbOpenMs?: number | null;
  /** Present once the app is ready when this launch applied Start over, or brought Recovery back. Show it once. */
  notice?: StartupNotice | null;
}

/** Codes set by crates/hangar-api/src/start_over.rs `startup_notice`. */
export type StartupNoticeCode =
  | "start_over_done"
  | "start_over_recovery_kept"
  | "start_over_recovery_restored"
  | "start_over_recovery_not_restored"
  | "start_over_waiting"
  | "start_over_not_done"
  /** crates/hangar-api/src/standalone_doc.rs `tidied_looks_notice`: the startup sweep removed leftover temporary looks. */
  | "leftover_looks_removed"
  /** crates/hangar-api/src/lib.rs `compact_at_start_if_requested`: the data file was shrunk at this start (or couldn't be). */
  | "data_file_shrunk";

export interface StartupNotice {
  code: StartupNoticeCode;
  tone: "info" | "attention";
  title: string;
  detail: string;
  /** Raw error text for "Technical details" (start_over_recovery_not_restored only). */
  technical?: string | null;
}

/**
 * hangar_api::ShrinkSuggestion: Code Hangar's data file has at
 * least 500 MB and a quarter of its size unused. Only ever a suggestion.
 */
export interface ShrinkSuggestion {
  unusedBytes: number;
  fileBytes: number;
}

/** hangar_api::StartOverStatus: a start over still waiting for a restart. */
export interface StartOverStatus {
  waiting: boolean;
  /** true: Keep Recovery, false: Erase Recovery too, null: nothing waits or the request can't be read. */
  keepRecovery: boolean | null;
}

/** hangar_api::StartOverCancelResult: what "Cancel start over" did. */
export interface StartOverCancelResult {
  /** false when no start over was waiting, so nothing was withdrawn. */
  cancelled: boolean;
  keptRecovery: boolean;
  /** The copy of Recovery saved for the request was deleted; the data file still holds everything. */
  recoveryCopyRemoved: boolean;
}

export type ShellOpenMode = "known" | "viewer" | "automatic" | "manual";

export interface OpenTargetInspection {
  inputPath: string;
  targetKind: "file" | "folder";
  knownProjectRoot?: string | null;
  automaticProjectRoot: string;
  viewerRoot: string;
}

export interface DirectFilePreview {
  inputPath: string;
  viewerRoot: string;
  preview: FilePreview;
}

export interface OpenTargetPreparation {
  inputPath: string;
  targetKind: "file" | "folder";
  projectRoot: string;
  projectId: number;
  rootId: number;
  nodeId?: number | null;
  scanJobId?: string | null;
  scanAlreadyRunning: boolean;
  openMode: ShellOpenMode;
  temporary: boolean;
  /** The project is paused: it opened as it is and must not be scanned. */
  scanPaused?: boolean;
}

export interface OpenTargetScanStart {
  jobId: string;
  startedHere: boolean;
}

export interface ShellIntegrationStatus {
  available: boolean;
  markdownRegistered: boolean;
  contextMenuRegistered: boolean;
  runAtLogin: boolean;
  runAtLoginOwnedByCurrentEdition: boolean;
  runAtLoginOwnerExecutable?: string | null;
  backgroundRefreshEnabled: boolean;
  closeToTray: boolean;
  ownedByCurrentEdition: boolean;
  defaultGuidePending: boolean;
  ownerExecutable?: string | null;
}

export interface SystemResourceProfile {
  logicalCpuCount: number;
  totalMemoryBytes?: number | null;
  availableMemoryBytes?: number | null;
  gpuAcceleration: string;
  dedicatedVramBytes?: number | null;
  plans: PerformanceModePlan[];
}

export interface PerformanceModePlan {
  mode: "balanced" | "priority" | "max" | string;
  label: string;
  cpuThreads: number;
  processPriority: string;
  scanBatchSize: number;
  memoryBudgetBytes?: number | null;
  notes: string[];
}

export interface ProcessResourceUsage {
  cpuPercent: number;
  logicalCpuCount: number;
  memoryWorkingSetBytes?: number | null;
  memoryPrivateBytes?: number | null;
  totalMemoryBytes?: number | null;
  availableMemoryBytes?: number | null;
  gpuSummary: string;
  gpuUsagePercent?: number | null;
  sampled: boolean;
}

/** Explorer: one drive letter and what the last measurement of it found. */
export interface ExplorerDrive {
  letter: string;
  path: string;
  label: string;
  fileSystem: string;
  connection: "internal" | "external" | "removable";
  totalBytes: number | null;
  freeBytes: number | null;
  measuredAt: string | null;
  measuredBytes: number | null;
  measuredFiles: number | null;
  measureComplete: boolean;
  measuring: ExplorerMeasureProgress | null;
}

export interface ExplorerMeasureProgress {
  drive: string;
  path: string;
  state: "running" | "completed" | "stopped" | "failed";
  files: number;
  folders: number;
  bytes: number;
  elapsedMs: number;
  message: string | null;
}

export type ExplorerMark = "project" | "containsProject" | "looksLikeProject" | "none";

export interface ExplorerEntry {
  name: string;
  path: string;
  kind: "folder" | "file" | "link";
  bytes: number | null;
  files: number | null;
  folders: number | null;
  newestMs: number | null;
  // "live" is no longer produced: opening a folder never measures.
  sizeSource: "measured" | "file" | "unknown";
  mark: ExplorerMark;
  projectId: number | null;
}

export interface ExplorerListing {
  path: string;
  parent: string | null;
  totalBytes: number | null;
  mark: ExplorerMark;
  projectId: number | null;
  entries: ExplorerEntry[];
  moreCount: number;
  moreBytes: number;
  unknownCount: number;
  driveMeasured: boolean;
}

/** Refresh: where one project's folder is now. */
export interface ProjectLocation {
  projectId: number;
  path: string;
  status: "here" | "moved" | "missing" | "driveOff" | "unknown";
  newPath: string | null;
}

export interface ProjectSummary {
  id: number;
  name: string;
  path: string;
  source: string;
  contextCount: number;
  pinned: boolean;
  protectedLevel?: string | null;
  scanState: ProjectScanState;
  scanRootId?: number | null;
  /** Name given in the Antigravity (Gemini) IDE when it differs from the folder basename. */
  antigravityName?: string | null;
  /** True when the owning AI app still lists this project as active (open/recent), not archived. */
  isCurrent?: boolean;
  /** Owning AI app slug for the badge: "codex" | "claude" | "antigravity" | "cursor" | "hermes" | … */
  app?: string | null;
  /** Every app this project is used in (primary `app` plus others) — drives the app filter. */
  apps?: string[];
}

export interface ProjectDetail extends ProjectSummary {}

/** One reversible AI-app de-registration: the app's registry file was backed up then
 * deleted; restoring copies the backup back. Returned by `removeProjectFromApps`. */
export interface AppRemovalRecord {
  app: string;
  originalPath: string;
  backupPath: string;
}

/** AI Assist "explain this file" send-gate preview (connector edition only). */
export interface AiExplainPreview {
  blocked: string[];
  sendChars: number;
  estTokens: number;
  language: string;
}

export interface AiWalkthroughSection {
  id: string;
  title: string;
  startLine: number;
  endLine: number;
  snippetHash: string;
  sendChars: number;
  contextBytes: number;
  estTokens: number;
}

export interface AiWalkthroughPreview {
  blocked: string[];
  language: string;
  sections: AiWalkthroughSection[];
  defaultSectionIds: string[];
  sendChars: number;
  estTokens: number;
  sourceChars: number;
  maxBatchBytes: number;
  truncated: boolean;
}

export interface AiFollowUpResult {
  conversationId: string;
  sectionId: string;
  turn: number;
  remainingTurns: number;
  answer: string;
}

export interface AiGlossaryEntry {
  term: string;
  definition: string;
  count: number;
}

export interface AiGlossaryState {
  enabled: boolean;
  seeds: AiGlossaryEntry[];
  entries: AiGlossaryEntry[];
}

export interface CodeAnnotation {
  id: number;
  nodeId: number;
  snippetHash: string;
  lineStart: number;
  lineEnd: number;
  note: string;
  anchorState: "current" | "moved" | "ambiguous" | "stale" | "unchecked";
  createdAt: string;
  updatedAt: string;
}

/** AI provider mode: off (default — nothing leaves the machine), a local model server, or an
 * external API the user configures. No provider is ever hardcoded as a default. */
export type AiProviderMode = "off" | "local" | "api" | "codex";

/** Wire format the configured provider speaks: Chat Completions–compatible (`/v1/chat/completions`,
 * the de-facto standard most local servers and API providers speak) or Messages-API–compatible
 * (`/v1/messages`). Named for the protocol, not any vendor. */
export type AiProviderFormat = "chat_completions" | "messages_api" | "codex_oauth";

/** The user's configured AI Assist provider (connector edition only). The API key is NOT here —
 * it lives only in the OS keychain. */
export interface AiProviderConfig {
  mode: AiProviderMode;
  baseUrl: string;
  model: string;
  format: AiProviderFormat;
}

/** One General AI option's own saved details (the three options keep
 * their settings side by side). Never a key. */
export interface GeneralAiOption {
  baseUrl: string;
  model: string;
  format: AiProviderFormat | "";
}

/** General AI's three options, the active one, and for which service the online key is saved.
 * Never the key itself. */
export interface GeneralAiOptionsView {
  active: AiProviderMode;
  local: GeneralAiOption;
  online: GeneralAiOption;
  codex: GeneralAiOption;
  onlineHost: string | null;
  /** savedHosts: every service General AI keeps a key for (changing the address never loses one). */
  key: { saved: boolean; savedFor: string | null; forOnlineService: boolean; savedHosts?: string[] };
}

export interface AiLocalProviderCandidate {
  label: string;
  baseUrl: string;
  format: AiProviderFormat;
  models: string[];
}

export interface AiSendDisclosure {
  method: string;
  url: string;
  requestBody: string;
  fallbackRequestBody: string | null;
  transport: string;
  mode: "local" | "api" | "codex";
  model: string;
  format: AiProviderFormat;
  sendChars: number;
  estTokens: number;
}

/** Aggregate estimates for model calls made during this running app session. No prompt/response
 * content is retained, and the soft cap is an advisory warning rather than a hidden block. */
export interface AiUsageStatus {
  sessionStartedUnix: number;
  requestCount: number;
  estimatedInputTokens: number;
  estimatedOutputTokens: number;
  estimatedTotalTokens: number;
  softCapTokens: number | null;
  remainingTokens: number | null;
  overSoftCap: boolean;
  projectedTotalTokens: number;
  wouldExceedSoftCap: boolean;
  projectedOutputAllowance: number;
}

/** An optional AI-enriched project summary (connector edition), via the configured provider. */
export interface AiProjectSummary {
  summary: string;
  estimatedInputTokens: number;
  model: string;
}

/** A persisted "remove from AI apps", recoverable from Recover even after a restart. */
export interface PersistedAppRemoval {
  id: string;
  projectName: string;
  removedAtUnix: number;
  records: AppRemovalRecord[];
}

/** A local, no-network "what this project does" card from its README + manifests. */
export interface ProjectContextSummary {
  kinds: string[];
  readmeTitle: string | null;
  readmeExcerpt: string | null;
  runCommands: string[];
  manifestFiles: string[];
  markdownFiles: string[];
}

export interface NavItem {
  id: number;
  projectId: number;
  nodeId?: number | null;
  parentNavId?: number | null;
  path: string;
  displayPath: string;
  displayName: string;
  itemKind: "directory" | "file" | string;
  priority: number;
  isContext: boolean;
  isMarkdown: boolean;
  isSensitive: boolean;
  protectedLevel?: string | null;
  childCount: number;
  fullyScanned: boolean;
  collapseDefault: boolean;
  scanError?: string | null;
  aggregateApparentBytes?: number | null;
  aggregateAllocatedBytes?: number | null;
  aggregatePhysicalBytes?: number | null;
  aggregateBytesPartial: boolean;
  cloudOnly: boolean;
  /** Last-modified time as a Unix-epoch-seconds string (from the scanned node); used for "sort by date". */
  modifiedAt?: string | null;
  children: NavItem[];
}

export interface NavChildrenPage {
  items: NavItem[];
  total: number;
  hasMore: boolean;
}

export interface FolderExplanation {
  navId: number;
  projectId: number;
  displayPath: string;
  displayName: string;
  itemKind: string;
  classification: string;
  confidence: string;
  summary: string;
  signals: string[];
  caveats: string[];
  childCount: number;
  apparentBytes?: number | null;
  allocatedBytes?: number | null;
  physicalBytes?: number | null;
  footprintPartial: boolean;
  protectedLevel?: string | null;
  fullyScanned: boolean;
  scanError?: string | null;
  /** The folder's place in Code Hangar's list (set by the screen from the tree item), so
   * Review & clean can check just this folder. */
  nodeId?: number | null;
}

export interface InvestigationHandle {
  rootId: number;
  jobId: string;
  path: string;
}

export interface InvestigationOwner {
  relation: string;
  name: string;
  path: string;
}

export interface FolderInvestigation {
  rootId: number;
  rootNodeId?: number | null;
  path: string;
  explanation?: FolderExplanation | null;
  owners: InvestigationOwner[];
  isOrphan: boolean;
  fileCount: number;
  totalBytes: number;
  hasGit: boolean;
}

export interface ContextFile {
  navId: number;
  nodeId: number;
  projectId: number;
  path: string;
  displayName: string;
  priority: number;
  contextRank: number;
  contextGroup: string;
  recommendationReason: string;
  recommended: boolean;
  isSensitive: boolean;
  protectedLevel?: string | null;
}

export interface GitRepoSummary {
  projectId: number;
  hasGit: boolean;
  currentBranch?: string | null;
  headRef?: string | null;
  originUrl?: string | null;
  metadataError?: string | null;
}

export interface ProjectFootprintSummary {
  projectId: number;
  name: string;
  path: string;
  apparentBytes: number;
  allocatedBytes?: number | null;
  physicalBytes?: number | null;
  footprintPartial: boolean;
}

export interface DashboardSummary {
  totalProjects: number;
  totalItems: number;
  contextFiles: number;
  indexedDocuments: number;
  nonIndexedItems: number;
  partialItems: number;
  gitProjects: number;
  sensitiveFiles: number;
  protectedFiles: number;
  scanRoots: number;
  largestProjects: ProjectFootprintSummary[];
  staleOrDirty: string;
  adaptersNeedingReview: number;
}

export interface AdapterSummary {
  id: number;
  name: string;
  version: string;
  adapterType: string;
  source: string;
  enabled: boolean;
  description: string;
}

export interface MarkdownLink {
  label: string;
  target: string;
  isRemote: boolean;
}

export interface NodeRelationship {
  nodeId: number;
  projectId: number;
  path: string;
  displayName: string;
  itemKind: string;
  kind: string;
  confidence: string;
  evidence?: string | null;
}

export interface RelationshipIssue {
  nodeId: number;
  projectId: number;
  kind: string;
  confidence: string;
  target: string;
  evidence?: string | null;
}

export interface NodeRelationships {
  nodeId: number;
  projectId: number;
  outgoing: NodeRelationship[];
  incoming: NodeRelationship[];
  issues: RelationshipIssue[];
  /**
   * Only on File links' own read: true when these links were read as last saved (some
   * scan unfinished, nothing rebuilt), so "no links" is held back and rows are marked.
   */
  asLastSaved?: boolean;
}

export interface GraphNode {
  nodeId: number;
  projectId: number;
  path: string;
  displayName: string;
  itemKind: string;
  graphKind: string;
  confidence: string;
  details: string[];
  physicalBytes?: number | null;
  protectedOrSensitive: boolean;
  sharedProjectIds: number[];
}

export interface GraphEdge {
  sourceNodeId: number;
  sourceProjectId?: number | null;
  targetNodeId: number;
  kind: string;
  confidence: string;
  evidence?: string | null;
}

export interface GraphIssue {
  nodeId: number;
  projectId?: number | null;
  sourcePath?: string | null;
  kind: string;
  confidence: string;
  target: string;
  evidence?: string | null;
}

export interface GraphMap {
  projectId: number;
  nodes: GraphNode[];
  edges: GraphEdge[];
  issues: GraphIssue[];
  totalNodes: number;
  totalEdges: number;
  totalIssues: number;
  partial: boolean;
  /**
   * Only on the File links page's own read (hangar-api project_graph_map_for_display):
   * the project folders whose links may be out of date. Links are then shown as last
   * saved, never as proof that a file is used or unused. Left out on a "Load all items"
   * batch, which keeps the list from the first load.
   */
  outOfDateScans?: OutOfDateLinkScan[];
  /** False on a "Load all items" batch: only unfinished scans are listed, the disk look was skipped. */
  foldersChecked?: boolean;
}

export interface OutOfDateLinkScan {
  scanRootId: number;
  projectId: number | null;
  /** The folder's name as the project list shows it. */
  name: string;
  /**
   * "changed": the folder changed after its last full scan. "not_fully_scanned": its last
   * scan didn't finish. "part_unreadable": a scan finished but couldn't read an item.
   * "missing": the folder can't be found.
   */
  reason: "changed" | "not_fully_scanned" | "part_unreadable" | "missing" | "unreachable";
  /** For part_unreadable: one plain sentence naming the item (never a private one) and why. */
  detail: string | null;
  /**
   * Whether scanning the folder again can bring its links up to date. For part_unreadable
   * it is true only for a file Windows didn't let Code Hangar read or that changed while
   * being read (a re-scan may read it), never for an item limit.
   */
  rescanHelps: boolean;
}

export type GraphMapExpansionStatus = "idle" | "loading" | "pausing" | "paused" | "complete" | "error";

export interface GraphMapExpansionState {
  status: GraphMapExpansionStatus;
  loadedItems: number;
  totalItems: number;
  message?: string | null;
}

export interface OrphanCandidate {
  nodeId: number;
  projectId: number;
  projectName: string;
  path: string;
  displayName: string;
  confidence: string;
  reason: string;
  physicalBytes?: number | null;
  footprintPartial: boolean;
}

export interface OrphanCandidates {
  candidates: OrphanCandidate[];
  total: number;
  /** Projects in scope the search couldn't look at: their file links need working out again after a scan. */
  projectsNotChecked?: number;
}

export interface OrphanStatus {
  nodeId: number;
  projectId: number;
  evaluated: boolean;
  isCandidate: boolean;
  candidateKind?: string | null;
  confidence?: string | null;
  reason?: string | null;
  incomingReferences: number;
  protectedOrSensitive: boolean;
  physicalBytes?: number | null;
  footprintPartial: boolean;
}

export interface LostProjectCandidate {
  projectId: number;
  nodeId?: number | null;
  navId?: number | null;
  candidateKind: string;
  displayName: string;
  path: string;
  confidence: string;
  reason: string;
  signals: string[];
  apparentBytes: number;
  physicalBytes?: number | null;
  footprintPartial: boolean;
}

export interface LostProjectCandidates {
  candidates: LostProjectCandidate[];
  total: number;
}

export interface DuplicateMember {
  nodeId: number;
  projectId: number;
  projectName: string;
  path: string;
  displayName: string;
  physicalBytes?: number | null;
  footprintPartial: boolean;
}

export interface DuplicateGroup {
  id: number;
  sizeBytes: number;
  hashPartial: string;
  confidence: string;
  reason: string;
  memberCount: number;
  physicalBytes?: number | null;
  footprintPartial: boolean;
  members: DuplicateMember[];
}

export interface DuplicateCandidates {
  groups: DuplicateGroup[];
  total: number;
}

export interface ConfirmedDuplicateGroup {
  fullHash: string;
  sizeBytes: number;
  memberCount: number;
  reclaimableBytes: number;
  confidence: string;
  members: DuplicateMember[];
}

export interface DuplicateConfirmation {
  targetNodeId: number;
  confirmedGroups: ConfirmedDuplicateGroup[];
  checkedFiles: number;
  bytesHashed: number;
  reclaimableBytes: number;
  partial: boolean;
}

/** Live progress of an on-demand full-hash duplicate confirmation. */
export interface DuplicateConfirmProgress {
  checkedFiles: number;
  totalFiles: number;
  bytesHashed: number;
  totalBytes: number;
}

/** Status of an on-demand duplicate-confirmation job (full-hash verification runs off-thread). */
export interface DuplicateConfirmStatus {
  jobId: string;
  /** running | cancelling | completed | cancelled | failed */
  state: string;
  targetNodeId: number;
  message: string;
  error: string | null;
  progress: DuplicateConfirmProgress;
  result: DuplicateConfirmation | null;
}

export interface DiscoverySignal {
  kind: string;
  label: string;
  detail?: string | null;
  confidence: string;
}

export interface DiscoverySourceHit {
  scanLimited?: boolean;
  /** With scanLimited: some conversations may be missing (without it, only project folders may be). */
  conversationsMayBeMissing?: boolean;
  /** With scanLimited: the source's time budget ran out (otherwise it held too much to read in one go). */
  ranOutOfTime?: boolean;
  sourceKind: string;
  sourceLabel: string;
  path: string;
  exists: boolean;
  detail?: string | null;
}

export interface InstalledApp {
  id: string;
  label: string;
  present: boolean;
}

/** One tool a project's shortcut can start, and whether this PC can find it now. */
export interface CliToolOption {
  id: string;
  label: string;
  found: boolean;
  /** Where it was found, for the person to recognise. Never used to start anything. */
  path: string | null;
  /** True when more than one program on this PC answers to the name (npm installs often leave
   *  a second copy), so the person can see which one a command prompt would start. */
  multiple: boolean;
  /** True when the person typed this name themselves, so Code Hangar knows nothing about it. */
  custom: boolean;
  /** True when this project's shortcut offers it. */
  chosen: boolean;
}

/** The tools one project's shortcut offers, and which of them that project has chosen. */
export interface CliShortcutState {
  options: CliToolOption[];
  chosen: CliToolOption[];
  primaryId: string | null;
}

/** What was opened, so the app can say it in the status line. */
export interface CliSessionOpened {
  id: string;
  label: string;
  folder: string;
}

export interface ProjectDiscoveryCandidate {
  path: string;
  displayName: string;
  projectKind: string;
  confidence: string;
  score: number;
  sourceKinds: string[];
  signals: DiscoverySignal[];
  alreadyRegistered: boolean;
  existingProjectId?: number | null;
  overlapKind: string;
  nestedUnderRegistered?: string | null;
  containsRegisteredRoots: string[];
  estimatedFiles?: number | null;
  estimatedBytes?: number | null;
  estimatePartial: boolean;
}

export interface SessionDiscoveryCandidate {
  path: string;
  displayName: string;
  sourceKind: string;
  sourceLabel: string;
  sessionKind: string;
  confidence: string;
  linkedProjectPaths: string[];
  linkedRegisteredProjectIds: number[];
  association: "registered_project" | "unregistered_project_reference" | "loose_session" | string;
  /** Source-file last-modified time (epoch ms) for recency sorting; null when stat failed. */
  modifiedMs?: number | null;
}

export interface SessionPreview {
  path: string;
  displayName: string;
  sessionKind: string;
  sizeBytes: number;
  /** Cumulative source/transcript byte window requested for this response. */
  previewLimitBytes: number;
  truncated: boolean;
  /** Raw Source remains bounded even when the readable conversation is complete. */
  sourceTruncated: boolean;
  text: string;
  /** Conversation-only window for Rendered; Source always uses the raw text. */
  renderedText?: string | null;
  redactedCount: number;
  revealed: boolean;
  /** File created / last-modified time (epoch ms), when the filesystem reports it. */
  createdMs?: number | null;
  modifiedMs?: number | null;
}

export type RecapAiSourceMode = "combined" | "git" | "session";

export interface SessionChangeSet {
  path: string;
  sourceKind: string;
  coverage: SessionChangeCoverage;
  files: SessionFileChange[];
  editCount: number;
  addedLines: number;
  removedLines: number;
  redactedCount: number;
  parsedRecords: number;
  omittedRecords: number;
}

export interface SessionChangeCoverage {
  level: "full" | "direct_edits" | "none" | string;
  label: string;
  note: string;
}

export interface SessionFileChange {
  path: string;
  edits: SessionChangeEdit[];
  addedLines: number;
  removedLines: number;
  reality?: SessionFileReality | null;
  /** Set in saved Git changes: the file had other names (hard links) when they were saved. */
  hadOtherNames?: boolean;
}

export interface SessionFileReality {
  status: "applied" | "reverted" | "drifted" | "file_missing" | "unverified" | string;
  label: string;
  note: string;
  observedMs?: number | null;
}

export interface ProjectReviewCheckpoint {
  projectId: number;
  reviewedAt: string;
  sessionCutoffMs: number;
  /** Content-free identity for the set of undated session records acknowledged at this checkpoint. */
  undatedSessionFingerprint?: string | null;
  gitFingerprint?: string | null;
  gitHead?: string | null;
}

export interface ReviewLedgerEntry {
  id: number;
  projectId: number;
  nodeId?: number | null;
  sourceKind: string;
  sourceRef: string;
  sourceModifiedMs?: number | null;
  observedAt: string;
  origin?: string | null;
  sessionId?: string | null;
  beforeHash?: string | null;
  afterHash?: string | null;
  previousEntryHash?: string | null;
  entryHash: string;
  encodedBytes: number;
  changeSet: SessionChangeSet;
}

export interface SessionChangeEdit {
  source: string;
  summary: string;
  provenance?: string | null;
  confidence?: "observed" | "retained" | "inferred" | string | null;
  reality?: SessionFileReality | null;
  request?: string | null;
  hunks: SessionDiffHunk[];
  addedLines: number;
  removedLines: number;
}

export interface SessionDiffHunk {
  header: string;
  oldStart?: number | null;
  newStart?: number | null;
  lines: SessionDiffLine[];
}

export interface SessionDiffLine {
  kind: "context" | "added" | "removed" | "note" | string;
  content: string;
  oldLine?: number | null;
  newLine?: number | null;
}

export interface ProjectDiscoveryReport {
  candidates: ProjectDiscoveryCandidate[];
  sessions: SessionDiscoveryCandidate[];
  searchedLocations: DiscoverySourceHit[];
  durationMs: number;
  totalCandidates: number;
  totalSessions: number;
}

export interface FilePreview {
  nodeId: number;
  projectId: number;
  path: string;
  displayPath: string;
  displayName: string;
  mode: PreviewMode;
  state: PreviewState;
  fileKind: FileKind;
  sizeBytes?: number | null;
  truncated: boolean;
  previewLimitBytes: number;
  systemErrorCode?: number | null;
  wasRevealed: boolean;
  source?: string | null;
  renderedHtml?: string | null;
  blockedReason?: string | null;
  headings: string[];
  links: MarkdownLink[];
  /** How the shown text was decoded. Only the two UTF-8 values can be edited;
   * absent when no text was read (or from an older backend). */
  textEncoding?: PreviewTextEncoding | null;
}

/** `windows-<code page>` is this PC's own ANSI code page (`windows-1252` on a Western European PC). */
export type PreviewTextEncoding = "utf-8" | "utf-8-bom" | "utf-16le" | "utf-16be" | "windows-1252" | `windows-${number}` | "not-utf-8";

export interface QuickOpenResult {
  nodeId: number;
  projectId: number;
  label: string;
  path: string;
  itemKind: string;
  score: number;
}

export interface DocumentHit {
  nodeId: number;
  projectId: number;
  title: string;
  path: string;
  snippet: string;
  /** Set by the screen: what kind of result this is. Only "doc" comes from the index. */
  kind?: "doc" | "code" | "conversation" | "file" | "database";
  /** A conversation result: its reference in the conversation list. */
  sessionPath?: string | null;
  /** A deep-search result: its search and number, for Show in folder. */
  deepJobId?: string;
  deepHitId?: number;
  /** A conversation result: how far into the file the words are, so it opens there. */
  matchBytes?: number | null;
}

export interface DeepSearchHit {
  id: number;
  kind: "conversation" | "file" | "database";
  projectId: number | null;
  nodeId: number | null;
  title: string;
  path: string;
  sessionPath: string | null;
  snippet: string;
  /** A conversation read as a plain file: how far into it the words are (bytes). */
  matchBytes?: number | null;
}

export interface DeepSearchStatus {
  jobId: string;
  state: "running" | "done" | "stopped" | "failed";
  phase: string;
  filesRead: number;
  bytesRead: number;
  skippedFiles: number;
  /** Generated folders (installed libraries, build output, caches) left out. */
  generatedFoldersSkipped: number;
  current: string | null;
  elapsedMs: number;
  hitCount: number;
  hits: DeepSearchHit[];
  truncated: boolean;
  message: string | null;
}

export interface DocumentSearchResult {
  hits: DocumentHit[];
  truncated: boolean;
  durationMs: number;
}

export interface PreviewPolicy {
  allowSensitiveReveal: boolean;
  relaxNonStrongProtectedPreview: boolean;
}

export interface RecentItem {
  nodeId: number;
  projectId?: number | null;
  itemKind: string;
  path: string;
  openedAt: string;
}

export interface PinnedItem {
  nodeId: number;
  projectId?: number | null;
  itemKind: string;
  path: string;
  pinnedAt: string;
}

export interface Comment {
  id: number;
  nodeId: number;
  projectId?: number | null;
  body: string;
  author: string;
  source: string;
  createdAt: string;
  updatedAt: string;
}

export interface ScanRoot {
  id: number;
  path: string;
  enabled: boolean;
  lastScannedAt?: string | null;
}

export interface WatcherStatus {
  generatedAtMs: number;
  pollIntervalMs: number;
  debounceMs: number;
  staleProjects: number;
  changedProjects: number;
  projects: WatcherProjectStatus[];
  focused?: FocusedWatcherStatus | null;
  message: string;
}

export interface WatcherProjectStatus {
  projectId?: number | null;
  scanRootId: number;
  name: string;
  path: string;
  state: "clean" | "stale" | "missing" | "needs_scan" | "empty" | "disabled" | string;
  reason: string;
  lastScannedAt?: string | null;
  rootModifiedAt?: number | null;
}

export interface FocusedWatcherStatus {
  projectId: number;
  state: "clean" | "dirty" | string;
  changedContextFiles: number;
  currentNode?: WatcherNodeStatus | null;
  message: string;
}

export interface WatcherNodeStatus {
  nodeId: number;
  path: string;
  displayName: string;
  state: "clean" | "changed" | "missing" | "untracked" | string;
  isMarkdown: boolean;
  isContext: boolean;
  storedMtime?: string | null;
  liveMtime?: string | null;
  storedSize?: number | null;
  liveSize?: number | null;
}

export interface FileChangeEvent {
  id: number;
  projectId: number;
  projectName: string;
  projectPath: string;
  nodeId?: number | null;
  path: string;
  displayName: string;
  changeKind: "created" | "modified" | "removed" | string;
  observedAt: string;
  modifiedAt?: string | null;
  sizeBytes?: number | null;
  apps: string[];
}

export interface DbMaintenanceReport {
  beforeBytes: number;
  afterBytes: number;
  freedBytes: number;
}

/** What removing a project from Code Hangar's list affects (project_removal_summary). */
export interface ProjectRemovalSummary {
  /** Notes and comments the person can keep or delete, including ones kept from an earlier removal of the same folder. */
  notesAndComments: number;
  /** Review marks or saved reviews exist; they are erased either way. */
  reviewHistory: boolean;
  /** An example project: its folder can't be added again, so keeping its notes isn't offered. */
  exampleProject: boolean;
  /** Comments on items outside the project folder: erased either way, not part of notesAndComments. */
  unkeepableNotes?: number;
}

/**
 * A note kept when its project left Code Hangar's list, still waiting to come
 * back (kept_notes_waiting). Code Hangar never deletes these by itself;
 * Settings › Project folders lists them with Delete.
 */
export interface KeptNote {
  /** Sent back unchanged to delete it. */
  kind: "comment" | "codeNote";
  id: number;
  /** Groups the notes of one folder; sent back to delete them all. */
  folderKey: string;
  /** The folder as it was in the list when the project was removed. */
  folder: string;
  /** The item's place inside the folder, "" for the project itself. */
  itemPath: string;
  /** The start of the note as plain text (whitespace folded). */
  preview: string;
  /** The note is longer than the preview. */
  truncated: boolean;
  /** Lines of a code note; null for comments. */
  lineStart: number | null;
  lineEnd: number | null;
  createdAt: string;
  keptAt: string;
  /** folderNotAdded: the folder isn't in the list. itemNotInList: the folder is back, its file isn't. */
  reason: "folderNotAdded" | "itemNotInList";
}

export interface ScanStatus {
  jobId: string;
  state: string;
  scanPhase: string;
  scannedFiles: number;
  indexedDocuments: number;
  startedAtMs: number;
  phaseStartedAtMs?: number | null;
  lastProgressAtMs?: number | null;
  updatedAtMs: number;
  estimatedTotalFiles?: number | null;
  estimatedTotalBytes?: number | null;
  workerCount?: number | null;
  estimateMs?: number | null;
  scanMs?: number | null;
  bodyReadMs?: number | null;
  persistMs?: number | null;
  finalizeMs?: number | null;
  accountingSelectMs?: number | null;
  accountingComputeMs?: number | null;
  accountingUpdateMs?: number | null;
  partial: boolean;
  rootIds: number[];
  rootPaths: string[];
  currentPath?: string | null;
  error?: string | null;
  message: string;
}

export interface ProtectedZone {
  id: number;
  patternType: string;
  pattern: string;
  level: string;
  source: string;
}

export interface SecurityStatus {
  outboundNetwork: string;
  mutationExecutor: string;
  agentIpc: string;
  activeFeatures: string[];
  notes: string[];
}

export interface AutomationAgentSummary {
  id: number;
  name: string;
  scopes: string[];
  projectIds: number[];
  enabled: boolean;
  createdAt: string;
  lastSeenAt?: string | null;
}

export interface AutomationCredential {
  agent: AutomationAgentSummary;
  token: string;
  endpoint: string;
  protocol: string;
}

/**
 * Result of pairing the installed Connector CLI. The access token is written
 * directly to Windows Credential Manager by the native backend and is never
 * returned to the renderer.
 */
export interface AutomationCliPairing {
  agent: AutomationAgentSummary;
  profile: string;
  credentialAccount: string;
  protocol: string;
}

export interface AutomationStatus {
  enabled: boolean;
  endpoint?: string | null;
  protocol?: string | null;
  registeredAgents: number;
  message: string;
}

export interface ConnectedAppStatus {
  host: string;
  label: string;
  configPath: string;
  configExists: boolean;
  readable: boolean;
  registered: boolean;
}

export interface AgentActionRequest {
  id: number;
  agentId?: number | null;
  agentName: string;
  kind: string;
  targetCommentId?: number | null;
  proposedBody?: string | null;
  detail?: string | null;
  status: string;
  createdAt: string;
  resolvedAt?: string | null;
  currentBody?: string | null;
  currentSource?: string | null;
  targetKind?: string | null;
  targetId?: number | null;
  projectId?: number | null;
  payloadJson?: string | null;
  resultJson?: string | null;
  crossScope?: boolean;
}

/** Where AI-requested backups and moves go, and how AI moves and deletes are confirmed. */
/** A private-file permission the person gave an AI app, listed with a Stop button. */
export interface AiPrivateGrant {
  id: number;
  app: string;
  path: string | null;
  /** "file": one read. "project": until the person closes Code Hangar's window. */
  kind: "file" | "project";
  expiresAtMs: number;
}

/** A key an AI app asked the person to type into Code Hangar (the app never sees it). */
export interface AiKeyEntryItem {
  requestId: number;
  appName: string;
  entry: "general_ai" | "jev" | "jev_openrouter";
  host: string | null;
  address: string | null;
}

/** A permanent delete an AI app asked for, waiting in the person's list. */
export interface AiPurgeItem {
  requestId: number;
  appName: string;
  /** "recovery": an item in a recovery folder. "backup": a whole backup. */
  kind: "recovery" | "backup";
  targetId: number;
  /** Where the item came from, or the backup's folder. */
  label: string;
  /** Already gone (deleted some other way); the list closes it. */
  gone: boolean;
  createdAt: string;
}

export interface AiPurgeOutcome {
  deleted: number;
  closedRequests: number;
  problems: string[];
}

export interface AiRequestSettings {
  backupFolder: string | null;
  recoveryFolder: string | null;
  /** True: an AI move or delete waits in the request list. False: a Windows question. */
  moveDeleteInList: boolean;
}

/** The human-supplied approval-gate state for agent_request_resolve. */
export interface ResolveInputs {
  backupDir?: string | null;
  holdingRoot?: string | null;
  includeProtectedOptIn?: boolean;
  crossScopeAuthorized?: boolean;
}

export interface AutomationActivityEntry {
  id: number;
  agentId?: number | null;
  agentName?: string | null;
  method: string;
  status: string;
  detail: string;
  createdAt: string;
}

/** An AI app's action Code Hangar is carrying out now (AI Connector). */
export interface AiAppActionRunning {
  id: number;
  agentId: number;
  appName: string;
  action: string;
  description: string;
  startedAtMs: number;
  /** The existing Stop that fits it, or null. */
  stop: "find_projects" | "codex" | "backup" | null;
  /** Why there is no Stop. */
  wait: "windows_question" | "program" | "ai_answer" | "short" | "";
}

/** Something an AI app asked Code Hangar to show the person. */
export interface AiAppShow {
  kind: "project" | "conversation" | "file" | "old_copies" | "recovery" | "what_changed" | "loose_file";
  appName?: string;
  projectId?: number;
  nodeId?: number;
  path?: string;
  label?: string;
}

export interface AutomationReadGrant {
  id: number;
  agentId: number;
  nodeId: number;
  expiresAtMs: number;
  revoked: boolean;
}

export interface RecoveryOperation {
  id: number;
  /** The journal's operation kind. Review & clean's delete modes write
   *  `ReviewDeleteOperationKind` values; those are never undone or resumed. */
  kind: ReviewDeleteOperationKind | string;
  status: string;
  targetNodeId?: number | null;
  targetFingerprint?: string | null;
  createdAt: string;
  startedAt?: string | null;
  error?: string | null;
  totalItems: number;
  doneItems: number;
  pendingItems: number;
  failedItems: number;
}

export interface RecoveryPending {
  enabled: boolean;
  pending: boolean;
  operations: RecoveryOperation[];
  message: string;
}

/**
 * recovery_resolve's decision. `rollback` checks (or undoes) unfinished actions.
 * The three `recycle_*` choices close a Recycle Bin send Code Hangar couldn't
 * settle by itself; each checks again first and never deletes a file.
 */
export type RecoveryResolveDecision =
  | "rollback"
  | "recycle_put_back"
  | "recycle_remove_safety_names"
  | "recycle_keep_safety_copies";

export interface RecoveryResolveResult {
  action: string;
  recoveredOperations: number;
  rolledBackItems: number;
  message: string;
}

export interface MutationTokenResult {
  action: string;
  token: string;
}

export interface MutationBackupSummary {
  backupId: number;
  manifestPath: string;
  totalBytes: number;
  verified: boolean;
  itemCount: number;
  /** Files a delete backup left out because they couldn't be read; the delete keeps them. */
  notBackedUp?: Array<{ path: string; reason: string }>;
}

export interface MutationMoveEntry {
  originalPath: string;
  storedPath?: string | null;
  outcome: string;
  bytes: number;
  spaceRecovered: number;
  detail?: string | null;
}

export interface MutationMoveSummary {
  retainedContent?: boolean;
  operationId: number;
  entries: MutationMoveEntry[];
  spaceRecovered: number;
  moved: number;
  skipped: number;
  failed: number;
  removedDirs: number;
  removedLinks: number;
  /** The move was stopped at a file boundary. Everything counted above really
   *  happened and stays restorable; `notReached` items were never touched. */
  cancelled?: boolean;
  /** Plan items the move never reached because it was stopped. */
  notReached?: number;
  /** After a stop, items put back at their original path. The held copies are
   *  deliberately KEPT, so both copies exist and nothing was given up. */
  returnedToOrigin?: number;
  /** Items whose original path was already occupied, so nothing was written
   *  there. Their held copies are untouched and still restorable by hand. */
  returnBlocked?: number;
  /** Items the return could not process. Their held copies are unchanged. */
  returnFailed?: number;
}

/** Where a Delete check that lists ticked folders kept as one item is: listing them, reading
 *  each file, then reading every file of the list again. Each only reads. */
export type DeleteCheckPhase = "listing" | "checking" | "rechecking";

/** What the running backup, move, delete or Recycle Bin send is on right now,
 *  or a Delete check listing ticked folders. Polled while one is in flight. */
export interface MutationProgress {
  phase: "backup" | "move" | "delete" | "recycle" | DeleteCheckPhase | string;
  doneItems: number;
  totalItems: number;
  doneBytes: number;
  totalBytes: number;
  /** The project-relative item the engine is working on. */
  current: string;
  /** A stop was asked for and takes effect at the next file boundary. */
  cancelling: boolean;
}

export interface MutationProtectedPreview {
  protected: string[];
  reparse: string[];
}

export interface MutationRestoreSummary {
  entryId: number;
  outcome: string;
  originalPath: string;
  restoredPath?: string | null;
  conflictPath?: string | null;
  reregisteredPath?: string | null;
  /** Scan-root id of reregisteredPath: the screen starts the normal scan for it. */
  reregisteredRootId?: number | null;
}

/**
 * Which Recovery group Restore all lists (read-only). `folder`: files whose original
 * path is `root` or inside it; `action`: files moved by one past action (`null`: no
 * recorded action). Files inside `excludeRoots` belong to other groups.
 */
export type RestorableEntriesScope =
  | { kind: "folder"; root: string; excludeRoots: string[] }
  | { kind: "action"; operationId: number | null; excludeRoots: string[] };

/** Every file of one Recovery group still in the recovery folder, on every page. */
export interface MutationRestorableEntries {
  entries: MutationStoredEntry[];
  /** Every matching file, including any left out of `entries`. */
  total: number;
  /** True when `entries` holds fewer files than `total`. */
  truncated: boolean;
}

export interface MutationFinalRemoveSummary {
  entryId: number;
  freedBytes: number;
}

// Project/batch final-cleanup contract. The single-entry summary above remains for
// compatibility with older mutation backends, but new UI must use this preview-bound
// contract so unsupported objects can stay held without disabling cleanup globally.
export type FinalRemoveScope =
  | { kind: "project"; groupId: string }
  | { kind: "groups"; groupIds: string[] }
  | { kind: "allEligible" };

export type FinalRemoveEligibility = "ready" | "needsArchiveV2" | "blocked";

export type FinalRemoveReasonCode =
  | "archiveVerified"
  | "legacyContentOnly"
  | "archiveMissing"
  | "archiveCorrupt"
  | "unsupportedReparse"
  | "unsupportedEfs"
  | "unsupportedObjectStream"
  | "externalHardlink"
  | "nonNtfs"
  | "cloudOrRecall"
  | "locked"
  | "identityChanged"
  | "insufficientSpace"
  | "permissionDenied"
  | "helperUnsigned"
  | "helperUntrusted"
  | "releaseManifestMismatch"
  | "uacCancelled"
  | "capacityBlocked"
  | "scratchCleanupPending"
  | "stopRequested"
  | "archiveFailed"
  | "helperFailed"
  | "notReached"
  | "answeredNotFinished"
  | "descendantKept"
  | "interrupted";

export type FinalRemoveObjectArchiveState =
  | "none"
  | "contentOnlyLegacy"
  | "pending"
  | "objectCompleteVerified"
  | "invalid";

export interface FinalRemoveObjectDecision {
  entryId: number;
  groupId: string;
  topologyGroupId: string;
  relativePath: string;
  kind: "file" | "directory";
  lifecycle: "held" | "deleting" | "deleted" | "restored";
  eligibility: FinalRemoveEligibility;
  reasonCode: FinalRemoveReasonCode;
  reason: string;
  remediation?: string;
  archiveId?: string | null;
  objectArchiveState: FinalRemoveObjectArchiveState;
  heldVolumeId: string;
  heldVolumeLabel: string;
  logicalBytes: number;
  allocatedBytes?: number | null;
  measurement: "exactStreams" | "logicalUpperBound" | "unknown";
}

export interface FinalRemoveVolumeImpact {
  volumeId: string;
  label: string;
  alreadyFreedFromSourceBytes: number;
  heldAllocatedBytes: number;
  projectedReleaseBytes: number;
  archiveRetainedAllocatedBytes: number;
  freeBytesBefore?: number | null;
  freeBytesAfter?: number | null;
  observedDeltaBytes?: number | null;
  quality: "exactObjectAllocation" | "estimated" | "observedNoisy";
}

export interface FinalRemoveBlockedSubtree {
  root: string;
  count: number;
  reasonCodes: FinalRemoveReasonCode[];
}

export interface FinalRemoveProjectPreview {
  groupId: string;
  projectName: string;
  originalRoot: string;
  totalObjects: number;
  ready: number;
  needsArchiveV2: number;
  blocked: number;
  blockedSubtrees: FinalRemoveBlockedSubtree[];
}

export interface FinalRemoveBatchPreview {
  previewId: string;
  previewDigest: string;
  expiresAt: string;
  projects: FinalRemoveProjectPreview[];
  objects: FinalRemoveObjectDecision[];
  volumes: FinalRemoveVolumeImpact[];
  eligibleTopologyGroupIds: string[];
  requiresElevation: boolean;
  maxDeleteObjects: number;
  blockedObjects: number;
  archivesRetained: true;
}

export interface FinalRemoveConfirmationToken {
  token: string;
  previewId: string;
  previewDigest: string;
  expiresAt: string;
}

export interface FinalRemoveBatchStart {
  previewId: string;
  previewDigest: string;
  selectedTopologyGroupIds: string[];
  confirmationToken: string;
}

export interface FinalRemoveBatchStartSummary {
  jobId: string;
  batchId: string;
}

export type FinalRemoveItemState =
  | "planned"
  | "archiveFinalizing"
  | "archiveVerified"
  | "blocked"
  | "deleteIntent"
  | "deleted"
  | "deleteFailed"
  | "kept"
  | "reconciledDeleted";

export interface FinalRemoveBatchProgress {
  batchId: string;
  phase:
    | "waitingForUac"
    | "verifyingArchives"
    | "roundtrip"
    | "parentDisposition"
    | "deleting"
    | "cleaningDirs"
    | "stoppingAfterCurrentTopologyGroup"
    | "finished"
    | "interrupted";
  total: number;
  completed: number;
  currentPath?: string | null;
}

export interface FinalRemoveProjectResult {
  groupId: string;
  deleted: number;
  kept: number;
  failed: number;
  originalRoot?: string;
  residualExists?: boolean;
  residualEmpty?: boolean;
}

export interface FinalRemoveItemResult {
  entryId: number;
  state: FinalRemoveItemState;
  reasonCode?: FinalRemoveReasonCode;
  error?: string;
}

export interface FinalRemoveBatchResult {
  batchId: string;
  status: "completed" | "partial" | "cancelled" | "failed" | "interrupted";
  requestedObjects: number;
  deletedObjects: number;
  keptObjects: number;
  failedObjects: number;
  projects: FinalRemoveProjectResult[];
  volumes: FinalRemoveVolumeImpact[];
  items: FinalRemoveItemResult[];
  archiveRetained: true;
}

export interface FinalRemoveBatchStatus {
  progress: FinalRemoveBatchProgress;
  result?: FinalRemoveBatchResult | null;
}

export interface MutationRecoveryDashboard {
  available: boolean;
  finalRemove: {
    state: "idle" | "active" | "interrupted" | "unknown";
    batchId?: string | null;
    jobId?: string | null;
    phase?: FinalRemoveBatchProgress["phase"] | null;
    message: string;
  };
  message: string;
}

export interface MutationLockInspection {
  path: string;
  state: string;
}

export interface MutationActivityOperation {
  id: number;
  /** Past actions include Review & clean's delete kinds (`ReviewDeleteOperationKind`). */
  kind: ReviewDeleteOperationKind | string;
  status: string;
  targetNodeId?: number | null;
  targetFingerprint?: string | null;
  /** Space this action freed on the files' own drive. A move to a recovery
   *  folder on the same drive frees nothing, so it is 0 for a move. */
  recoveredBytes?: number | null;
  /** The size of what this action handled: the sum of its finished items'
   *  recorded sizes (for a move, what was moved). Null when none recorded one. */
  doneItemBytes?: number | null;
  createdAt: string;
  startedAt?: string | null;
  finishedAt?: string | null;
  error?: string | null;
  /** Only for the `ReviewDeleteOperationKind` kinds: what the delete or Recycle Bin
   *  send recorded. Absent for every other kind. */
  reviewDelete?: ReviewDeleteActivity | null;
}

export interface MutationActivityItem {
  id: number;
  operationId: number;
  nodeId?: number | null;
  action: string;
  fromPath?: string | null;
  toPath?: string | null;
  bytes?: number | null;
  status: string;
  /** Why this item failed, in the backend's own words (shown in plain words, raw under Technical details). */
  detail?: string | null;
}

export interface MutationActivityBackup {
  id: number;
  level: string;
  destination: string;
  manifestPath: string;
  totalBytes?: number | null;
  verified: boolean;
  createdAt: string;
  /** Delete backup…: "deleting" (an earlier delete didn't finish) or "partial"
   *  (some copies stayed). A deleted backup isn't listed at all. */
  deleteState?: "deleting" | "partial" | null;
}

/** Recovery › Backups › Delete backup… (mutation_delete_backup_check). Read-only. */
export interface BackupDeleteFacts {
  backupId: number;
  folder: string;
  bytes: number;
  files: number;
  /** Deleted files whose only copy is this backup, all folders together. */
  onlyCopyFiles: number;
  /** Files included above whose deleted version an older record could not identify. */
  unverifiedDeletedVersions?: number;
  /** Included in onlyCopyFiles: sent to the Recycle Bin, the last copy once it is emptied. */
  recycledFiles?: number;
  onlyCopy: { folder: string; name: string; files: number; unverifiedDeletedVersions?: number; recycledFiles?: number }[];
  /** Of those, files another backup also lists, made by an older version of
   *  Code Hangar: its copy can't be verified, so it doesn't count. */
  unverifiableOtherCopies?: number;
  /** An earlier delete of this backup didn't finish. */
  unfinished: boolean;
  /** Its folder and list of files are already gone. */
  alreadyGone: boolean;
  /** Its folder can't be found and no delete of it started: moved, renamed or
   *  deleted outside Code Hangar. Only-copy counts then come from the journal. */
  folderMissing?: boolean;
  blocker?: { code: "heldFiles" | "previousVersions" | "unfinishedAction" | "listUnreadable"; message: string } | null;
  /** Its list of files is gone and nothing else needs it: "Forget this backup" is offered. */
  canForget?: boolean;
  /** Binds the delete to exactly these facts. */
  digest: string;
}

/** mutation_delete_backup_start result. */
/** What "Forget this backup" did: nothing was deleted. */
export interface BackupForgotten {
  operationId: number;
  backupId: number;
  folder: string;
}

export interface BackupDeleteSummary {
  operationId: number;
  backupId: number;
  folder: string;
  deletedFiles: number;
  deletedBytes: number;
  alreadyGoneFiles: number;
  kept: { path: string; reason: string }[];
  /** Every listed file and the list are gone; the backup leaves Recovery. */
  complete: boolean;
  /** The backup folder itself was removed (it held nothing else). */
  folderRemoved: boolean;
}

export interface MutationStoredEntry {
  id: number;
  operationId?: number | null;
  originalPath: string;
  storedPath: string;
  size?: number | null;
  fileCount?: number | null;
  riskLevel?: string | null;
  backupId?: number | null;
  spaceRecovered: number;
  scheduledDeleteAt?: string | null;
  status: string;
}

export interface MutationActivityLog {
  enabled: boolean;
  operations: MutationActivityOperation[];
  items: MutationActivityItem[];
  backups: MutationActivityBackup[];
  storedEntries: MutationStoredEntry[];
  backupsTotal?: number;
  verifiedBackupsTotal?: number;
  operationsTotal?: number;
  failedOperationsTotal?: number;
  backupsNextBeforeId?: number | null;
  operationsNextBeforeId?: number | null;
  storedEntriesNextBeforeId?: number | null;
  /** Files still in a recovery folder (`quarantined`) on EVERY page: the set
   *  Restore, Restore all and Delete permanently start from. `storedEntries` is
   *  one page, so a count taken from it is a page count, not this total. */
  restorableEntriesTotal?: number;
  /** Every recorded stored entry, any status, on every page. */
  storedEntriesTotal?: number;
  message: string;
}

// ---------------------------------------------------------------------------
// Review & clean › Delete.
// The wire contract of mutation_delete_check / _confirm / _start,
// mutation_backup_folder_check / _reveal and mutation_recycle_bin_open /
// mutation_recycle_status. Every field name is the exact camelCase JSON the
// Rust commands send or accept, so change both sides together. Only a person in
// the app reaches these commands: no connected-app route maps to them.
// ---------------------------------------------------------------------------

/** The three ways Review & clean deletes one reviewed cleanup check (wire values). */
export type ReviewDeleteMode = "backupThenDelete" | "recycleBin" | "noBackup";

/**
 * The journal kind each mode writes (pending-recovery rows and past actions):
 * backupThenDelete → delete_after_backup, recycleBin → recycle,
 * noBackup → delete_no_backup.
 */
export type ReviewDeleteOperationKind = "delete_after_backup" | "delete_no_backup" | "recycle";

/** Why a file stays in the project instead of being deleted or sent to the Recycle Bin. */
export type ReviewDeleteKeptReason =
  /** A private file, such as .env or a key. */
  | "private"
  /** Inside a protected location. */
  | "protected"
  /** Shared with another project. */
  | "shared"
  /** Open in another program. */
  | "inUse"
  /** Carries hidden extra data (a named stream other than the download mark). */
  | "extraData"
  /** Has more than one name (a hard link). */
  | "multiName"
  | "tooBigForRecycleBin"
  /** The path is too long for the Recycle Bin. */
  | "pathTooLong"
  /** Windows would read the name as a different file (a trailing dot or space,
   *  or a device name such as CON), so it is never sent to the Recycle Bin. */
  | "nameReadDifferently"
  /** The Recycle Bin on its drive would have to empty older items to take it. */
  | "wouldEmptyRecycleBin"
  /** Back up, then delete: the verified backup doesn't cover this file. */
  | "notInBackup"
  /** One of Code Hangar's own copies: inside a live backup or a recovery folder it keeps. */
  | "codeHangarCopy"
  | "changedSinceCheck"
  /** On a drive where Code Hangar can't confirm a delete (anything but NTFS). */
  | "unprovableDrive"
  /** A link (junction, symbolic link or other reparse point): never followed or
   *  deleted, and neither is what it points to. */
  | "link"
  /** Synced by a cloud service such as OneDrive: never deleted from here. */
  | "cloudOnly"
  /** Reached through a link or a cloud-synced folder, so never read or deleted. */
  | "insideLink"
  /** A link points here (at it, or at a folder holding it), so it stays. */
  | "linkTarget"
  /** A link whose target Code Hangar couldn't read. */
  | "unreadLink"
  /** A link whose target Code Hangar couldn't read may point here, so it stays. */
  | "besideUnreadLink";

/** A link or cloud-synced entry that stays, by project-relative path (`\` separators). */
export interface ReviewDeleteStayingLink {
  path: string;
  kind: "link" | "cloudOnly" | "insideLink" | "linkTarget" | "unreadLink" | "besideUnreadLink";
}

export interface ReviewDeleteKeptGroup {
  reason: ReviewDeleteKeptReason;
  count: number;
  /** At most 8 names, each the last path segment only, never a full path. */
  examples: string[];
}

/** Why a file the delete reached is still in the project. */
export type ReviewDeleteFailedReason = "inUse" | "accessDenied" | "pathTooLong" | "error";

export interface ReviewDeleteFailedGroup {
  reason: ReviewDeleteFailedReason;
  count: number;
  /** At most 8 names, each the last path segment only, never a full path. */
  examples: string[];
}

/**
 * Whether Send to the Recycle Bin can take this drive's files. Reported on every
 * check, whatever the mode, so the dialog can show or disable the card before it
 * is picked. `notOffered` hides the card (the mode isn't enabled in this build).
 */
export type RecycleBinDriveState =
  | "fits"
  | "tooBig"
  | "off"
  | "removable"
  | "notNtfs"
  | "policyOff"
  | "unknownLimit"
  | "wouldEmptyOlder"
  | "noSafetyFolder"
  | "elevated"
  | "notOffered";

export interface RecycleBinDriveFacts {
  state: RecycleBinDriveState;
  /** The Recycle Bin's size limit on this drive, when Code Hangar could read it. */
  limitBytes?: number | null;
  /** What the Recycle Bin on this drive already holds. */
  usedBytes?: number | null;
  /** wouldEmptyOlder: about how much older content Windows would empty. */
  olderBytes?: number | null;
}

export interface ReviewDeleteDrive {
  /** Drive-letter form, for example "C:". */
  drive: string;
  /** About how much this mode frees on this drive. Always 0 for the Recycle Bin:
   *  the space is freed only when the Recycle Bin is emptied. */
  freedBytes: number;
  recycleBin?: RecycleBinDriveFacts | null;
}

export type ReviewDeleteBlockerCode =
  | "outOfDate"
  | "linkCheckRunning"
  | "notFullyScanned"
  | "busy"
  | "recoveryPending"
  | "linksOrCloud"
  | "tooMany"
  /** Folders kept as one item that the person ticked hold more than one check lists at once. */
  | "unlistedTooBig"
  /** The person pressed Stop while the check listed those folders: nothing was kept. */
  | "stopped";

/** Why nothing from this check can be deleted. `message` is plain text for the screen. */
export interface ReviewDeleteBlocker {
  code: ReviewDeleteBlockerCode;
  message: string;
}

export interface ReviewDeleteReady {
  files: number;
  folders: number;
  bytes: number;
  /** Units of work: Recycle Bin items (maximal clean subtrees) for recycleBin,
   *  otherwise the same as `files`. */
  items: number;
}

export interface ReviewDeleteBackupCoverage {
  id: number;
  /** The backup folder, read from Code Hangar's own records. */
  folder: string;
  coveredFiles: number;
}

/**
 * mutation_delete_check({ plan, mode, backupId }). The review is held in memory
 * by the backend for 5 minutes; nothing is journaled or changed.
 * - backupThenDelete without backupId: counts from the plan only (no hashing),
 *   `needsBackup: true` and no previewId/digest yet.
 * - With a blocker: no previewId/digest, zero counts, no drives, and
 *   `needsBackup: false`; nothing was stored.
 * - Otherwise previewId + digest ("v2:" + 64 hex) + expiresAt bind the exact list.
 */
export interface DeleteCheck {
  previewId?: string | null;
  digest?: string | null;
  mode: ReviewDeleteMode;
  /** ISO time the reviewed list stops being valid (5 minutes). */
  expiresAt?: string | null;
  needsBackup: boolean;
  ready: ReviewDeleteReady;
  kept: ReviewDeleteKeptGroup[];
  drives: ReviewDeleteDrive[];
  /** True only when nothing would stay, so the project folder would end up empty. */
  folderWouldEmpty: boolean;
  backup?: ReviewDeleteBackupCoverage | null;
  blocker?: ReviewDeleteBlocker | null;
  /**
   * Every link and cloud-synced entry that stays, and every file that stays
   * because of one (a link points to it, or it sits next to a link Code Hangar
   * couldn't read), sorted by path (at most 10,000 listed; `stayingLinksTotal`
   * counts them all).
   */
  stayingLinks?: ReviewDeleteStayingLink[];
  stayingLinksTotal?: number;
  /**
   * The whole list stays because a link points to the folder being cleaned or
   * to a folder above it. Absent otherwise.
   */
  linkHold?: DeleteLinkHold | null;
  /**
   * Every folder in the list the scan keeps as one item (node_modules, target,
   * .git and the like), and whether this check listed it.
   */
  unlisted?: DeleteUnlistedFolder[];
}

/** Which folders the scan keeps as one item a delete lists this time. Each has its own tick. */
export interface UnlistedInclude {
  /** Package, build and tool folders, which tools usually rebuild. */
  rebuildable: boolean;
  /** `.git` folders: the project's history, which no tool rebuilds. */
  git: boolean;
  /** Shared caches other programs use (pip, HuggingFace, torch, Cargo's registry, `.cache`).
   *  Deleting them frees space now, and those programs download the files again when needed. */
  caches: boolean;
  /** The project's own private files (.env, keys, credentials), which otherwise stay.
   *  With Back up, then delete the backup holds a copy of them. `.ssh` always stays. */
  private?: boolean;
  /** The project's own protected files other than Git history (settings written by hand). */
  protected?: boolean;
}

/** One folder the scan keeps as one item, as the Delete dialog shows it. */
export interface DeleteUnlistedFolder {
  /** Project-relative, `` separators. */
  path: string;
  /** `never` is .ssh: never listed or deleted. */
  kind: "rebuildable" | "git" | "never";
  /** The size the scan measured, when it did. */
  scannedBytes?: number | null;
  /** Listed and checked one by one in this check. */
  included: boolean;
  /** Code Hangar couldn't read everything inside it, so it stays as one item. */
  unreadable: boolean;
  /** When included: every file found inside now (`files`, `foundBytes`), the ones that can join the list (`eligibleFiles`, `bytes`), and the links inside (kept). */
  files: number;
  bytes: number;
  links: number;
  eligibleFiles?: number;
  foundBytes?: number;
  /** When included: each file was read one by one to check it now (false for the counts before a backup). */
  inspected?: boolean;
  /** Ticked, but it stays whole: a shared cache used by other programs, it holds (or is inside) another listed project, or a folder inside has its own Git history. */
  keptWhole?: "sharedCache" | "otherProject" | "gitRepo" | null;
}

/** A link that keeps the whole list: it points to the folder being cleaned or above it. */
export interface DeleteHeldLink {
  /** Project-relative, `\` separators, exactly as on disk. */
  path: string;
  /** Where it points, read from the link itself (never opened or followed). */
  target: string;
  /** 0: the folder being cleaned itself; 1: the folder holding it; and so on. */
  levelsAbove: number;
}

/** Opaque one-shot capability to open a native question for one exact check; not approval itself. */
export interface LinkHoldApprovalCapability {
  challenge: string;
  generation: number;
}

export interface DeleteLinkHold {
  /** At most 50 listed; `linksTotal` counts them all. */
  links: DeleteHeldLink[];
  linksTotal: number;
  /** Links in the list whose target couldn't be read. */
  unread: number;
  /** Every link that holds the list could be read, so the hold may be passed (AI Connector only). */
  passable: boolean;
  /** This check passed the hold: every other file can go, and the links stay. */
  passed: boolean;
  /** Present only on a completed, unpassed check. Consumed before the default-No Windows question. */
  approvalCapability?: LinkHoldApprovalCapability | null;
}

/**
 * What the Delete dialog's optional advice slot gets besides the way to delete: the check's link
 * hold, and a way to check the list again past it. The backend refuses that check unless a
 * one-shot capability from this exact check opens a native question; only Windows Yes followed
 * by a fresh exact backend match records the local approval (AI Connector only; the Local edition
 * never passes a slot).
 */
export interface DeleteLinkHoldPlace {
  linkHold: DeleteLinkHold | null;
  deletePastLink: () => void;
  /** Every link that stays in this check (holding the list or not), for singular/plural wording. */
  linksKept?: number;
  /** The folders kept as one item the person ticked for this check, when any. */
  unlisted?: UnlistedInclude;
}

/**
 * mutation_delete_confirm arguments. `shownCount` is the number on the button the
 * person pressed (`DeleteCheck.ready.files`); the backend refuses any other number.
 * `acknowledged` is the "I understand these files can't be recovered" tick, which
 * noBackup requires.
 */
export interface DeleteConfirmRequest {
  previewId: string;
  digest: string;
  mode: ReviewDeleteMode;
  shownCount: number;
  acknowledged: boolean;
}

/** A single-use grant for one reviewed list, one mode and one count; valid 5 minutes. */
export interface DeleteGrant {
  grant: string;
  expiresAt: string;
}

/** mutation_delete_start arguments. Blocking, like mutation_move_start. */
export interface DeleteStartRequest {
  grant: string;
  previewId: string;
  digest: string;
  mode: ReviewDeleteMode;
}

export interface ReviewDeleteDriveFreed {
  drive: string;
  freedBytes: number;
}

export interface DeleteSummary {
  operationId: number;
  mode: ReviewDeleteMode;
  /** Files deleted (or, for recycleBin, sent to the Recycle Bin). */
  doneFiles: number;
  doneBytes: number;
  /** recycleBin: items the Recycle Bin now holds from this send. */
  recycleItems?: number | null;
  kept: ReviewDeleteKeptGroup[];
  failed: ReviewDeleteFailedGroup[];
  /** The person pressed Stop; files not reached are still in the project. */
  stopped: boolean;
  /** Code Hangar can't confirm how the delete ended. File actions stay paused
   *  until the check at the next start settles it. */
  outcomeUnknown: boolean;
  /** The checked folder is now empty (or gone). Only then may the project
   *  also leave the list. */
  folderEmpty: boolean;
  /** The checked folder itself was removed (its path is gone). Never true
   *  without folderEmpty. */
  folderRemoved?: boolean;
  /** Measured from completed removals only; none for the Recycle Bin. */
  freedByDrive: ReviewDeleteDriveFreed[];
  /** backupThenDelete: the backup that holds the deleted files. It stays until the person deletes it in Recovery. */
  backup?: { id: number; folder: string } | null;
  /** recycleBin: Windows deleted `item` outright, so Code Hangar put its `count`
   *  files back in the project and stopped. */
  putBack?: { item: string; count: number } | null;
  /** Files the run never reached (Stop, or Code Hangar's own stop). They are
   *  still in the project. */
  notReached?: number;
  /** recycleBin: entries Windows also sent with a folder that weren't in the
   *  checked list. They are in the Recycle Bin, not deleted. `examples` holds
   *  at most 8 names, each the last path segment only. */
  unreviewedSent?: { count: number; examples: string[] } | null;
}

/** Why a picked backup folder can't be used. `message` is plain text for the screen. */
export type BackupFolderRefusalCode = "insideProject" | "protectedPlace" | "notEnoughSpace" | "unavailable";

/**
 * mutation_backup_folder_check({ plan, destination }): read-only, before anything
 * is copied. A same-drive folder is not refused (`sameDrive`); the dialog asks
 * "Back up there anyway" for a large backup.
 */
export interface BackupFolderCheck {
  ok: boolean;
  sameDrive: boolean;
  /** The destination's drive, for example "D:". */
  drive: string;
  freeBytes: number;
  neededBytes: number;
  refusal?: { code: BackupFolderRefusalCode; message: string } | null;
}

/** mutation_backup_start's optional purpose. "delete" backs up only the files the
 *  delete can take: private files are not copied and stay in the project. "deletePastLinkHold"
 *  is the same backup for a delete past a link hold: it claims the person's recorded local
 *  approval so a long backup can't expire it (AI Connector only; the backend refuses it otherwise). */
export type MutationBackupPurpose = "delete" | "deletePastLinkHold";

/** Where the items of one Recycle Bin send are now. */
export type RecycleItemStatus = "inRecycleBin" | "restoredOutside" | "gone" | "unknown";

/** mutation_recycle_status({ operationId }) returns one row per status. */
export interface RecycleStatusCount {
  status: RecycleItemStatus;
  count: number;
}

/**
 * Recovery › Past actions for one Review & clean delete or Recycle Bin send
 * (`MutationActivityOperation.reviewDelete`). The backend reads it from the
 * operation's plan record (`codehangar/review-delete-plan/1` in plan_json) and
 * its items, so the row never guesses a number.
 */
export interface ReviewDeleteActivity {
  mode: ReviewDeleteMode;
  /** The reviewed folder (the plan record's target root). */
  targetRoot: string;
  /** Files deleted, or for recycleBin sent to the Recycle Bin, by this action. */
  doneFiles: number;
  /** recycleBin: Recycle Bin items sent by this action. */
  recycleItems?: number | null;
  /** backupThenDelete: the backup that holds the deleted files, with its folder
   *  from Code Hangar's own records. It stays until the person deletes it in Recovery;
   *  `deleted` is true once they have. */
  backup?: { id: number; folder: string; deleted?: boolean } | null;
  /** Deleted past a link hold after the person's explicit local approval (AI Connector only):
   *  how many links stayed, and the compatible approval identity and time fields (RFC 3339). */
  linkHoldPass?: { linksKept: number; answeredBy: string; answeredAt: string } | null;
}

export type RiskTier = "green" | "yellow" | "orange" | "red" | "black";

export interface RecoverableBytes {
  owned: number;
  orphanedOnRemoval: number;
  total: number;
  partial: boolean;
}

export interface RecoverableSummary {
  targetNodeId: number;
  projectId: number;
  targetPath: string;
  targetKind: string;
  recoverableBytes: RecoverableBytes;
  sharedCount: number;
  protectedCount: number;
  sensitiveCount: number;
  partialFootprint: boolean;
}

export interface OperationPlanTarget {
  nodeId: number;
  projectId: number;
  kind: string;
  path: string;
  displayName: string;
}

export interface OperationPlanItem {
  nodeId?: number | null;
  path: string;
  displayName: string;
  itemKind: string;
  actionLabel: string;
  risk: RiskTier;
  confidence: string;
  sizeApparent: number;
  physicalBytes?: number | null;
  hardlinkGroup?: string | null;
  freesSpace: boolean;
  recursiveDir: boolean;
  childCount: number;
  partial: boolean;
}

export interface SharedAssetRef {
  projectId: number;
  projectName: string;
}

export interface SharedAsset {
  nodeId: number;
  path: string;
  displayName: string;
  physicalBytes?: number | null;
  referencedBy: SharedAssetRef[];
  confidence: string;
}

export interface DanglingAfter {
  referrerNodeId: number;
  path: string;
  missingPath: string;
  confidence: string;
  /** The project the referrer lives in (null when unresolved). */
  projectId: number | null;
  /** Human-readable name of that project, for badging. */
  projectName: string | null;
  /** "workflow" for a workflow→model reference, or the relationship-issue kind for a local break. */
  dependencyKind: string;
  /** True when the referrer is in a DIFFERENT project than the one being removed (higher risk). */
  crossProject: boolean;
}

export interface SensitiveFileRef {
  nodeId?: number | null;
  path: string;
  signature: string;
}

export interface ProtectedHit {
  nodeId?: number | null;
  path: string;
  level: string;
}

export interface GitWarning {
  projectId: number;
  message: string;
  confidence: string;
}

export interface ConfidenceSummary {
  high: number;
  medium: number;
  low: number;
  unknown: number;
}

export interface OperationPlan {
  mutationScope?: {
    fileCount: number;
    fileBytes: number;
    protectedFileCount: number;
    protectedFileBytes: number;
    retainedCount: number;
    retainedPaths: string[];
    /** Of retainedCount: folders kept as one item (node_modules and the like); their files aren't listed. */
    unlistedFolderCount?: number;
    unlistedFolderPaths?: string[];
    /** Of retainedCount: links (junctions, symbolic links). */
    linkCount?: number;
  };
  planId: string;
  schema: "operation_plan/1";
  createdAt: string;
  target: OperationPlanTarget;
  actionLabel: string;
  items: OperationPlanItem[];
  recoverableBytes: RecoverableBytes;
  sharedAssets: SharedAsset[];
  danglingAfter: DanglingAfter[];
  /** True when the dangling-impact scan hit its per-query row cap (more may exist). */
  danglingTruncated: boolean;
  sensitiveFiles: SensitiveFileRef[];
  protectedHits: ProtectedHit[];
  gitWarnings: GitWarning[];
  confidenceSummary: ConfidenceSummary;
  recommendedAction: string;
  readOnlyPreview: boolean;
  planStale: boolean;
  partialFootprint: boolean;
  /** False means empty dependent/shared lists are not proof that no links exist. */
  relationshipEvidenceComplete: boolean;
  externalServicesUnaffected: boolean;
  targetFingerprint: string;
  /** The files counted in "Files elsewhere that only this uses" (at most 200): each is in
   *  another project and is cleaned from that project. */
  orphanedFiles?: OrphanedFile[];
}

/** A file in another project whose only known link is the checked target. */
export interface OrphanedFile {
  nodeId: number;
  projectId: number;
  /** Its path in its own project. */
  path: string;
  displayName: string;
  bytes: number;
}

export interface RiskTierCount {
  tier: RiskTier;
  count: number;
  physicalBytes?: number | null;
}

export interface RiskReport {
  schema: "risk_report/1";
  generatedAt: string;
  target: OperationPlanTarget;
  actionLabel: string;
  readOnlyPreview: boolean;
  externalServicesUnaffected: boolean;
  recoverableBytes: RecoverableBytes;
  riskCounts: RiskTierCount[];
  sharedAssets: SharedAsset[];
  danglingAfter: DanglingAfter[];
  relationshipEvidenceComplete: boolean;
  /** True when the dangling-impact scan hit its per-query row cap (more may exist). */
  danglingTruncated: boolean;
  sensitiveFiles: SensitiveFileRef[];
  protectedHits: ProtectedHit[];
  gitWarnings: GitWarning[];
  confidenceSummary: ConfidenceSummary;
  recommendedAction: string;
  caveats: string[];
}

export interface PlanPreviewStatus {
  jobId: string;
  state: string;
  targetNodeId: number;
  actionLabel: string;
  message: string;
  error?: string | null;
  plan?: OperationPlan | null;
  report?: RiskReport | null;
}

export interface ExportResult {
  path: string;
  bytesWritten: number;
}
