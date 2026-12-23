import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { prepareDocumentSearchFilters } from "./documentSearch";
import { lastFolder, rememberFolder } from "./rememberedFolders";
import {
  readVisualAcceptanceState,
  shouldFailVisualAcceptanceCommand,
  visualAcceptanceDelayMs
} from "./visualAcceptance";
import type {
  AdapterSummary,
  AppRemovalRecord,
  PersistedAppRemoval,
  ProjectContextSummary,
  Comment,
  ControlledCheckRun,
  CorrectionStaticCheckReport,
  ContextFile,
  DashboardSummary,
  DirectFilePreview,
  DocumentSearchResult,
  DeepSearchStatus,
  DuplicateCandidates,
  DuplicateConfirmation,
  DuplicateConfirmStatus,
  EditableValueSet,
  EditSnapshotComparison,
  EditSnapshotRestoreResult,
  EditSnapshotSummary,
  UnlinkedPreviousVersion,
  UnlinkedPreviousVersionDeleted,
  ProjectVersionsCleanup,
  ProjectVersionsSummary,
  ExportResult,
  FileChangeEvent,
  FileEditPreview,
  FilePreview,
  FolderExplanation,
  FolderInvestigation,
  InvestigationHandle,
  GitRepoSummary,
  GraphMap,
  LostProjectCandidates,
  FinalRemoveBatchPreview,
  FinalRemoveBatchStart,
  FinalRemoveBatchStartSummary,
  FinalRemoveBatchStatus,
  FinalRemoveConfirmationToken,
  FinalRemoveScope,
  MutationRecoveryDashboard,
  MutationActivityLog,
  MutationBackupSummary,
  MutationFinalRemoveSummary,
  MutationLockInspection,
  MutationMoveSummary,
  MutationProgress,
  MutationProtectedPreview,
  MutationRestoreSummary,
  MutationRestorableEntries,
  RestorableEntriesScope,
  MutationTokenResult,
  MutationBackupPurpose,
  BackupDeleteFacts,
  BackupDeleteSummary,
  BackupForgotten,
  BackupFolderCheck,
  DeleteCheck,
  LinkHoldApprovalCapability,
  UnlistedInclude,
  DeleteConfirmRequest,
  DeleteGrant,
  DeleteStartRequest,
  DeleteSummary,
  RecycleStatusCount,
  ReviewDeleteMode,
  NavChildrenPage,
  NavItem,
  NodeRelationships,
  OperationPlan,
  PlanPreviewStatus,
  OrphanCandidates,
  OrphanStatus,
  OpenTargetInspection,
  OpenTargetPreparation,
  OpenTargetScanStart,
  PinnedItem,
  PreviewPolicy,
  PreviewMode,
  ProcessResourceUsage,
  InstalledApp,
  CliSessionOpened,
  CliShortcutState,
  ProjectDiscoveryReport,
  ProjectReviewCheckpoint,
  ProjectCheckDefinition,
  ProjectRemovalSummary,
  KeptNote,
  ExplorerDrive,
  ExplorerListing,
  ExplorerMeasureProgress,
  ProjectLocation,
  ProjectSummary,
  QuickOpenResult,
  RecentItem,
  RecoverableSummary,
  RecoveryPending,
  RecoveryResolveDecision,
  RecoveryResolveResult,
  ReviewLedgerEntry,
  RiskReport,
  ScanRoot,
  ScanStatus,
  SecurityStatus,
  ShellIntegrationStatus,
  SessionChangeSet,
  SessionPreview,
  StartupStatus,
  StartOverCancelResult,
  StartOverStatus,
  ShellOpenMode,
  ShrinkSuggestion,
  SystemResourceProfile,
  WatcherStatus,
  ValueEditRequest,
  ValueEditResult,
  ProtectedZone
} from "./types";

export type PerformanceMode = "balanced" | "priority" | "max";
type FixtureApi = typeof import("./fixtures")["fixtureApi"];

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

const hasTauri = () => typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);
export const hasTauriRuntime = hasTauri;

/**
 * Opt-in browser-only surface for visually exercising mutation review flows.
 * It is deliberately unavailable inside Tauri and outside development builds:
 * the fixture can demonstrate every confirmation/result state, but can never
 * acquire a disk-mutation capability.
 */
export function browserMutationAcceptanceEnabled(search?: string): boolean {
  if (!import.meta.env.DEV || hasTauri() || typeof window === "undefined") return false;
  const query = search ?? window.location.search;
  return new URLSearchParams(query).get("acceptanceMutation") === "fixture";
}

/**
 * Keep a local fallback API outside the startup graph until one of its methods
 * is actually called. Reading a method only creates a forwarding function; the
 * first load is shared by concurrent calls, successful loads stay memoized, and
 * a rejected load is cleared so a later call can retry.
 */
export function createLazyAsyncApi<T extends object>(load: () => Promise<T>): T {
  let loadedApi: Promise<T> | null = null;
  const resolveApi = () => {
    if (!loadedApi) {
      const attempt = load().catch((error) => {
        if (loadedApi === attempt) {
          loadedApi = null;
        }
        throw error;
      });
      loadedApi = attempt;
    }
    return loadedApi;
  };

  return new Proxy({} as T, {
    get(target, property, receiver) {
      // Do not masquerade as a Promise or turn harmless logging/serialization
      // into a fixture import. Actual API members are forwarded below.
      if (
        typeof property === "symbol"
        || property === "then"
        || property === "toJSON"
        || property === "inspect"
        || Object.prototype.hasOwnProperty.call(Object.prototype, property)
      ) {
        return Reflect.get(target, property, receiver);
      }
      return (...args: unknown[]) => resolveApi().then((loaded) => {
        const method = Reflect.get(loaded, property);
        if (typeof method !== "function") {
          throw new TypeError(`Lazy API member ${String(property)} is not callable.`);
        }
        return Reflect.apply(method, loaded, args);
      });
    }
  });
}

const fixtureApi = createLazyAsyncApi<FixtureApi>(() =>
  import("./fixtures").then((module) => module.fixtureApi)
);

const editingFixtureApi = createLazyAsyncApi<ReturnType<typeof import("./editingFixtures")["createEditingFixtureApi"]>>(async () => {
  const [editing, fixtures] = await Promise.all([import("./editingFixtures"), import("./fixtures")]);
  return editing.createEditingFixtureApi(fixtures.fixtureEditingStore);
});

function editingAcceptanceFallback<T>(run: () => Promise<T>): Promise<T> {
  if (!browserMutationAcceptanceEnabled()) {
    return Promise.reject(new Error("File editing rehearsal requires the explicit development-browser acceptance fixture; this runtime does not provide that command."));
  }
  return run();
}

async function prepareVisualAcceptanceFallback(command: string) {
  const state = readVisualAcceptanceState();
  const delayMs = visualAcceptanceDelayMs(state);
  if (delayMs > 0) {
    await new Promise((resolve) => window.setTimeout(resolve, delayMs));
  }
  if (shouldFailVisualAcceptanceCommand(state, command)) {
    throw new Error(`Acceptance fixture failure: ${command}`);
  }
}

export async function call<T>(command: string, args?: Record<string, unknown>, fallback?: () => Promise<T>): Promise<T> {
  if (hasTauri()) {
    return invoke<T>(command, args);
  }
  if (!fallback) {
    throw new Error(`Command ${command} is only available in the Tauri desktop runtime.`);
  }
  await prepareVisualAcceptanceFallback(command);
  return fallback();
}

function isMissingCommandError(error: unknown, command: string) {
  const message = (error instanceof Error ? error.message : String(error)).trim().toLowerCase();
  const expectedCommand = command.trim().toLowerCase();
  return message === `command ${expectedCommand} not found`
    || message === `unknown command ${expectedCommand}`
    || message === `unknown command: ${expectedCommand}`;
}

export async function optionalCommand<T>(command: string, args: Record<string, unknown> | undefined, fallback: () => Promise<T>): Promise<T> {
  if (hasTauri()) {
    try {
      return await invoke<T>(command, args);
    } catch (error) {
      if (isMissingCommandError(error, command)) {
        return fallback();
      }
      throw error;
    }
  }
  await prepareVisualAcceptanceFallback(command);
  return fallback();
}

async function recoveryPendingUnavailable(): Promise<RecoveryPending> {
  return {
    enabled: false,
    pending: false,
    operations: [],
    message: hasTauri()
      ? "This version of Code Hangar doesn't include file actions, so there's no unfinished action to check."
      : "The browser preview shows example data only, so there's no unfinished action to check."
  };
}

async function mutationActivityUnavailable(): Promise<MutationActivityLog> {
  return {
    enabled: false,
    operations: [],
    items: [],
    backups: [],
    storedEntries: [],
    restorableEntriesTotal: 0,
    storedEntriesTotal: 0,
    message: hasTauri()
      ? "This version of Code Hangar doesn't include file actions, so it has no past actions to show."
      : "The browser preview shows example data only, so it has no past actions to show."
  };
}

const FINAL_REMOVE_BATCH_UNAVAILABLE =
  "This version of Code Hangar can't delete a whole project or a list of files permanently. " +
  "Files in the recovery folder can still be restored. Install a newer version of Code Hangar before deleting them permanently.";

const MUTATION_RECOVERY_DASHBOARD_UNAVAILABLE =
  "Code Hangar can't confirm whether a permanent delete is running or was interrupted, because this version can't report it. " +
  "Files in the recovery folder can still be restored, but another permanent delete can't start.";

async function mutationRecoveryDashboardUnavailable(): Promise<MutationRecoveryDashboard> {
  return {
    available: false,
    finalRemove: {
      state: "unknown",
      batchId: null,
      jobId: null,
      phase: null,
      message: MUTATION_RECOVERY_DASHBOARD_UNAVAILABLE
    },
    message: MUTATION_RECOVERY_DASHBOARD_UNAVAILABLE
  };
}

function finalRemoveBatchCommand<T>(
  command: string,
  args: Record<string, unknown> | undefined,
  browserFixture: () => Promise<T>
): Promise<T> {
  if (!hasTauri()) {
    return call<T>(command, args, browserFixture);
  }
  return optionalCommand<T>(command, args, async () => {
    throw new Error(FINAL_REMOVE_BATCH_UNAVAILABLE);
  });
}

const REVIEW_DELETE_UNAVAILABLE =
  "This version of Code Hangar can't delete files from Review & clean. Nothing was deleted.";
const REVIEW_DELETE_BROWSER_ONLY =
  "Deleting files works only in the Code Hangar app, not in this browser preview. Nothing was deleted.";
const REVIEW_DELETE_EXAMPLE_PROJECT =
  "Example projects aren't real folders, so there's nothing to delete. Nothing changed.";
const RECYCLE_STATUS_UNAVAILABLE =
  "This version of Code Hangar can't check the Recycle Bin. Nothing changed.";

/** Recovery › Delete backup…: desktop only, and never a fixture. */
function backupDeleteCommand<T>(command: string, args: Record<string, unknown>): Promise<T> {
  return desktopOnlyCommand<T>(command, args, async () => {
    throw new Error("Deleting a backup works only in the Code Hangar app. Nothing was deleted.");
  }, "This version of Code Hangar can't delete backups. Nothing was deleted.");
}

/**
 * A command that only the desktop app can carry out. Inside Tauri it always
 * reaches the backend, and a build without the command reports so in plain words:
 * it never falls back to a fixture, so no synthetic result can claim that files
 * were deleted or sent to the Recycle Bin.
 */
function desktopOnlyCommand<T>(
  command: string,
  args: Record<string, unknown> | undefined,
  browserFallback: () => Promise<T>,
  unavailableMessage: string
): Promise<T> {
  if (!hasTauri()) {
    return call<T>(command, args, browserFallback);
  }
  return optionalCommand<T>(command, args, async () => {
    throw new Error(unavailableMessage);
  });
}

/**
 * Review & clean's delete fixture runs only in the explicit development-browser
 * acceptance mode. It keeps its results in memory and never changes an example
 * project, so the preview can show every state without deleting anything.
 */
function reviewDeleteFixture<T>(run: () => Promise<T>): () => Promise<T> {
  return () => browserMutationAcceptanceEnabled()
    ? run()
    : Promise.reject(new Error(REVIEW_DELETE_BROWSER_ONLY));
}

/** Example projects live only in Code Hangar's list, so the desktop app never asks to delete them. */
function refuseExampleProjectDelete(plan: OperationPlan): Promise<never> | null {
  const path = plan?.target?.path;
  return hasTauri() && typeof path === "string" && path.startsWith("fixture://")
    ? Promise.reject(new Error(REVIEW_DELETE_EXAMPLE_PROJECT))
    : null;
}

export const api = {
  startupStatus: () => call<StartupStatus>("startup_status", undefined, fixtureApi.startupStatus),
  residentStartedHidden: () => optionalCommand<boolean>("resident_started_hidden", undefined, async () => false),
  residentWindowVisible: () => optionalCommand<boolean>("resident_window_visible", undefined, async () => true),
  shellOpenTakePending: () => optionalCommand<string[]>("shell_open_take_pending", undefined, async () => []),
  openLocalFilePreview: (path: string, mode: PreviewMode, policy?: PreviewPolicy) =>
    call<DirectFilePreview | null>("open_local_file_preview", { path, mode, policy }),
  openLocalFilePreviewFull: (path: string, mode: PreviewMode, policy?: PreviewPolicy) =>
    call<DirectFilePreview | null>("open_local_file_preview_full", { path, mode, policy }),
  inspectOpenTarget: (path: string) =>
    call<OpenTargetInspection>("inspect_open_target", { path }),
  prepareOpenTarget: (
    path: string,
    openMode: ShellOpenMode,
    manualRoot?: string | null,
    performanceMode?: PerformanceMode
  ) => call<OpenTargetPreparation>("prepare_open_target", { path, openMode, manualRoot, performanceMode }),
  startOpenTargetScan: (rootId: number, performanceMode?: PerformanceMode) =>
    call<OpenTargetScanStart>("start_open_target_scan", { rootId, performanceMode }, async () => ({
      jobId: await fixtureApi.scanStart(),
      startedHere: true
    })),
  resolveOpenTarget: (projectId: number, path: string) =>
    call<number | null>("resolve_open_target", { projectId, path }),
  openTargetPreview: (projectId: number, path: string, mode: PreviewMode, policy?: PreviewPolicy) => {
    const backendMode: PreviewMode = mode === "edit" || mode === "values" ? "source" : mode;
    return call<FilePreview>("open_target_preview", { projectId, path, mode: backendMode, policy });
  },
  shellIntegrationStatus: () => optionalCommand<ShellIntegrationStatus>("shell_integration_status", undefined, async () => ({
    available: false,
    markdownRegistered: false,
    contextMenuRegistered: false,
    runAtLogin: false,
    runAtLoginOwnedByCurrentEdition: false,
    runAtLoginOwnerExecutable: null,
    backgroundRefreshEnabled: true,
    closeToTray: true,
    ownedByCurrentEdition: false,
    defaultGuidePending: false,
    ownerExecutable: null
  })),
  shellIntegrationSet: (markdownRegistered: boolean, contextMenuRegistered: boolean) =>
    call<ShellIntegrationStatus>("shell_integration_set", { markdownRegistered, contextMenuRegistered }),
  backgroundStartupSet: (enabled: boolean) =>
    call<ShellIntegrationStatus>("background_startup_set", { enabled }),
  backgroundRefreshNow: () => call<string | null>("background_refresh_now"),
  shellDefaultGuideDismiss: () => call<ShellIntegrationStatus>("shell_default_guide_dismiss"),
  shellOpenDefaultApps: () => call<void>("shell_open_default_apps"),
  recycleBinOpenProperties: () => call<void>("recycle_bin_open_properties"),
  projectsCachedSnapshot: () => optionalCommand<ProjectSummary[]>("projects_cached_snapshot", undefined, async () => []),
  cacheDiscoverySnapshot: (snapshot: string) => optionalCommand<void>("cache_discovery_snapshot", { snapshot }, async () => {
    if (hasTauri()) {
      throw new Error("Saving the discovery snapshot is unavailable in this backend. No synthetic cache was substituted.");
    }
    return fixtureApi.cacheDiscoverySnapshot(snapshot);
  }),
  readDiscoverySnapshot: () => optionalCommand<string | null>("read_discovery_snapshot", undefined, async () => {
    if (hasTauri()) {
      throw new Error("The saved discovery snapshot is unavailable in this backend. Fresh local discovery can still run; no synthetic inventory was substituted.");
    }
    return fixtureApi.readDiscoverySnapshot();
  }),
  saveLostProjectPresets: (presetsJson: string) => call<void>("save_lost_project_presets", { presetsJson }, () => fixtureApi.saveLostProjectPresets(presetsJson)),
  readLostProjectPresets: () => call<string>("read_lost_project_presets", undefined, fixtureApi.readLostProjectPresets),
  saveRememberedFolders: (foldersJson: string) => optionalCommand<void>("save_remembered_folders", { foldersJson }, async () => undefined),
  readRememberedFolders: () => optionalCommand<string>("read_remembered_folders", undefined, async () => "{}"),
  projectsList: () => call<ProjectSummary[]>("projects_list", undefined, fixtureApi.projectsList),
  projectsListLite: () => optionalCommand<ProjectSummary[]>("projects_list_lite", undefined, () => {
    // Older native backends may lack the lightweight variant. The full command
    // has the same no-argument ProjectSummary[] contract and still reads real
    // inventory. Its absence/failure must propagate, never load browser demos.
    return hasTauri() ? invoke<ProjectSummary[]>("projects_list") : fixtureApi.projectsList();
  }),
  projectGet: (projectId: number) => call<ProjectSummary | null>("project_get", { projectId }, () => fixtureApi.projectGet(projectId)),
  projectNavTree: (projectId: number) => call<NavItem[]>("project_nav_tree", { projectId }, () => fixtureApi.projectNavTree(projectId)),
  projectNavChildren: (projectId: number, parentNavId: number | null = null, limit = 200, offset = 0) =>
    call<NavChildrenPage>("project_nav_children", { projectId, parentNavId, limit, offset }, () => fixtureApi.projectNavChildren(projectId, parentNavId, limit, offset)),
  projectNavPath: (projectId: number, nodeId: number) =>
    call<NavItem[]>("project_nav_path", { projectId, nodeId }, () => fixtureApi.projectNavPath(projectId, nodeId)),
  projectGitStatus: (projectId: number) => call<GitRepoSummary>("project_git_status", { projectId }, () => fixtureApi.projectGitStatus(projectId)),
  folderExplanation: (navId: number) => call<FolderExplanation | null>("folder_explanation", { navId }, () => fixtureApi.folderExplanation(navId)),
  investigateFolder: (path: string, performanceMode?: string) => call<InvestigationHandle>("investigate_folder", { path, performanceMode }, () => fixtureApi.investigateFolder(path)),
  investigationReport: (rootId: number) => call<FolderInvestigation>("investigation_report", { rootId }, () => fixtureApi.investigationReport(rootId)),
  discardInvestigation: (rootId: number) => call<void>("discard_investigation", { rootId }, async () => {}),
  nodeFullPath: (nodeId: number, fallbackPath: string) => call<string>("node_full_path", { nodeId }, async () => fallbackPath),
  openNodeExternal: (nodeId: number) => call<void>("open_node_external", { nodeId }, async () => {
    throw new Error("Opening files in Windows works only in the Code Hangar app, not in this browser preview.");
  }),
  revealNodeExternal: (nodeId: number) => call<void>("reveal_node_external", { nodeId }, async () => {
    throw new Error("Showing files in File Explorer works only in the Code Hangar app, not in this browser preview.");
  }),
  revealProjectExternal: (projectId: number) => call<void>("reveal_project_external", { projectId }, async () => {
    throw new Error("Showing projects in File Explorer works only in the Code Hangar app, not in this browser preview.");
  }),
  revealSessionExternal: (path: string) => call<void>("reveal_session_external", { path }, async () => {
    throw new Error("Showing conversations in File Explorer works only in the Code Hangar app, not in this browser preview.");
  }),
  // The "open a tool here" shortcut exists only in the editions that can start a program
  // (mutation and above). A build without it answers "unknown command", which
  // optionalCommand turns into "no shortcut here" instead of an error on every project page.
  cliShortcutState: (projectId: number) => optionalCommand<CliShortcutState | null>("cli_shortcut_state", { projectId }, async () => null),
  // Whether opening a project's command-line tool asks Windows again after the tool updates.
  // Null where the edition can't open tools.
  cliAskWhenToolUpdates: () => optionalCommand<boolean | null>("cli_ask_when_tool_updates", undefined, async () => true),
  setCliAskWhenToolUpdates: (enabled: boolean) => call<boolean>("set_cli_ask_when_tool_updates", { enabled }, async () => enabled),
  cliToolAdd: (projectId: number, toolId: string) => call<CliShortcutState>("cli_tool_add", { projectId, toolId }, async () => {
    throw new Error("Choosing the tools this project's shortcut opens works only in the Code Hangar app, not in this browser preview.");
  }),
  cliToolRemove: (projectId: number, toolId: string) => call<CliShortcutState>("cli_tool_remove", { projectId, toolId }, async () => {
    throw new Error("Choosing the tools this project's shortcut opens works only in the Code Hangar app, not in this browser preview.");
  }),
  openProjectCli: (projectId: number, toolId?: string | null) => call<CliSessionOpened>("open_project_cli", { projectId, toolId: toolId ?? null }, async () => {
    throw new Error("Opening a tool in a project's folder works only in the Code Hangar app, not in this browser preview.");
  }),
  dashboardSummary: (includeFixtureProjects = true) => call<DashboardSummary>(
    "dashboard_summary",
    { includeFixtureProjects },
    () => fixtureApi.dashboardSummary(includeFixtureProjects)
  ),
  adaptersList: () => call<AdapterSummary[]>("adapters_list", undefined, fixtureApi.adaptersList),
  projectContextFiles: (projectId: number) => call<ContextFile[]>("project_context_files", { projectId }, () => fixtureApi.projectContextFiles(projectId)),
  // "edit" is a frontend-only view; the backend preview understands only "rendered"/"source", so
  // map it here at the boundary — the editor is fed the file's source.
  filePreview: (nodeId: number, mode: PreviewMode, recordRecent = true, policy?: PreviewPolicy, projectId?: number | null) => {
    const backendMode: PreviewMode = mode === "edit" || mode === "values" ? "source" : mode;
    return call<FilePreview>("file_preview", { nodeId, projectId, mode: backendMode, recordRecent, policy }, () => fixtureApi.filePreview(nodeId, backendMode, recordRecent, policy, projectId));
  },
  fileReveal: (nodeId: number, mode: PreviewMode, policy?: PreviewPolicy, projectId?: number | null) => {
    const backendMode: PreviewMode = mode === "edit" || mode === "values" ? "source" : mode;
    return call<FilePreview>("file_reveal", { nodeId, projectId, mode: backendMode, policy }, () => fixtureApi.fileReveal(nodeId, backendMode, policy, projectId));
  },
  quickOpen: (query: string, limit = 20) => call<QuickOpenResult[]>("quick_open", { query, limit }, () => fixtureApi.quickOpen(query, limit)),
  performanceSetMode: (mode: PerformanceMode) => call<void>("performance_set_mode", { mode }, async () => undefined),
  systemResourceProfile: () => call<SystemResourceProfile>("system_resource_profile", undefined, fixtureApi.systemResourceProfile),
  processResourceUsage: () => optionalCommand<ProcessResourceUsage>("process_resource_usage", undefined, fixtureApi.processResourceUsage),
  watcherStatus: (focusedProjectId?: number | null, currentNodeId?: number | null) =>
    call<WatcherStatus>("watcher_status", { focusedProjectId, currentNodeId }, () => fixtureApi.watcherStatus(focusedProjectId, currentNodeId)),
  recentFileChanges: (projectId?: number | null, limit = 40) =>
    optionalCommand<FileChangeEvent[]>("recent_file_changes", { projectId, limit }, async () => []),
  searchDocuments: (filters: { query: string; projectId?: number | null; indexedKind?: string; pathFilter?: string; nameFilter?: string; limit?: number; includeFixtureProjects?: boolean; performanceMode?: PerformanceMode }) => {
    const boundedFilters = prepareDocumentSearchFilters(filters);
    return call<DocumentSearchResult>("search_documents", { filters: boundedFilters }, () => fixtureApi.searchDocuments(boundedFilters));
  },
  /** Include code: reads the code files of the projects searched, live. Read-only. */
  searchCode: (filters: { query: string; projectId?: number | null; pathFilter?: string; nameFilter?: string; limit?: number }) =>
    call<DocumentSearchResult>("search_code", { filters }, async () => ({ hits: [], truncated: false, durationMs: 0 })),
  /** Stop the code search that is running. Changes nothing else. */
  searchCodeCancel: () => call<void>("search_code_cancel", {}, async () => undefined),
  /** The deep levels: AI conversations, or everything (databases included). Background; poll the status. */
  deepSearchStart: (request: { query: string; projectId?: number | null; everything: boolean; includeGenerated?: boolean; pathFilter?: string; nameFilter?: string }) =>
    call<string>("deep_search_start", request, async () => { throw new Error("This search needs Code Hangar's desktop app."); }),
  deepSearchStatus: (jobId: string, from: number) => call<DeepSearchStatus>("deep_search_status", { jobId, from }),
  deepSearchCancel: (jobId: string) => call<void>("deep_search_cancel", { jobId }, async () => undefined),
  /** Show a deep-search result in File Explorer; the place comes from the search's own record. */
  deepSearchReveal: (jobId: string, hitId: number) => call<void>("deep_search_reveal", { jobId, hitId }),
  resolveLocalLink: (projectId: number, fromNodeId: number, target: string) =>
    call<number | null>("resolve_local_link", { projectId, fromNodeId, target }, () => fixtureApi.resolveLocalLink(projectId, fromNodeId, target)),
  nodeRelationships: (projectId: number, nodeId: number) => call<NodeRelationships>("node_relationships", { projectId, nodeId }, () => fixtureApi.nodeRelationships(projectId, nodeId)),
  // checkFolders false: a "Load all items" batch, which keeps the first load's out-of-date list.
  projectGraphMap: (projectId: number, limit = 300, checkFolders = true) => call<GraphMap>("project_graph_map", { projectId, limit, checkFolders }, () => fixtureApi.projectGraphMap(projectId, limit)),
  graphOrphans: (limit = 50) => call<OrphanCandidates>("graph_orphans", { limit }, () => fixtureApi.graphOrphans(limit)),
  orphanAssetCandidates: async (filters: { minSizeBytes?: number; projectId?: number | null; assetKind?: string; minConfidence?: string; includePartial?: boolean; limit?: number; includeFixtureProjects?: boolean; performanceMode?: PerformanceMode }, signal?: AbortSignal) => {
    if (!signal || !hasTauri()) {
      return call<OrphanCandidates>("orphan_asset_candidates", { filters }, () => fixtureApi.orphanAssetCandidates(filters));
    }
    signal.throwIfAborted();
    const searchId = await call<number>("orphan_asset_search_prepare");
    const cancel = () => { void call<void>("orphan_asset_search_cancel", { searchId }).catch(() => undefined); };
    signal.addEventListener("abort", cancel, { once: true });
    try {
      if (signal.aborted) {
        cancel();
        signal.throwIfAborted();
      }
      const result = await call<OrphanCandidates>("orphan_asset_candidates", { filters, searchId });
      signal.throwIfAborted();
      return result;
    } catch (error) {
      if (!signal.aborted) cancel();
      throw error;
    } finally {
      signal.removeEventListener("abort", cancel);
    }
  },
  nodeOrphanStatus: (projectId: number, nodeId: number) =>
    call<OrphanStatus>("node_orphan_status", { projectId, nodeId }, () => fixtureApi.nodeOrphanStatus(projectId, nodeId)),
  lostProjectCandidates: (filters: { minSizeBytes?: number; projectId?: number | null; stalePreset?: string; signals?: string[]; keyword?: string; includePartial?: boolean; limit?: number; includeFixtureProjects?: boolean; performanceMode?: PerformanceMode }) =>
    call<LostProjectCandidates>("lost_project_candidates", { filters }, () => fixtureApi.lostProjectCandidates(filters)),
  projectDiscoveryReport: (limit = 100, includeLooseSessions = false, includeAgents = false, includeTechnicalCandidates = false, sessionLimit = limit, sessionInventoryOnly = false) =>
    call<ProjectDiscoveryReport>("project_discovery_report", { limit, sessionLimit, includeLooseSessions, includeAgents, includeTechnicalCandidates, sessionInventoryOnly }, () => fixtureApi.projectDiscoveryReport(limit, sessionLimit)),
  projectDiscoveryDeepScan: (rootPath: string, limit = 250, includeLooseSessions = false, includeAgents = false, includeTechnicalCandidates = false, sessionLimit = limit) =>
    call<ProjectDiscoveryReport>("project_discovery_deep_scan", { rootPath, limit, sessionLimit, includeLooseSessions, includeAgents, includeTechnicalCandidates }, () => fixtureApi.projectDiscoveryDeepScan(rootPath, limit, sessionLimit)),
  projectDiscoveryStep: () => call<string | null>("project_discovery_step", undefined, async () => null),
  /** Find all my projects with a Stop: null when the person stopped it (nothing was read into the list or added). */
  projectDiscoveryFindAll: (limit = 100, includeLooseSessions = false, includeAgents = false, includeTechnicalCandidates = false, sessionLimit = limit) =>
    call<ProjectDiscoveryReport | null>("project_discovery_report", { limit, sessionLimit, includeLooseSessions, includeAgents, includeTechnicalCandidates, sessionInventoryOnly: false, cancellable: true }, () => fixtureApi.projectDiscoveryReport(limit, sessionLimit)),
  /** Stops Find all my projects while it reads the AI apps' lists. Reading only, so nothing is lost. */
  projectDiscoveryCancel: () => call<boolean>("project_discovery_cancel", undefined, async () => false),
  /** After a stopped Find all: the folders it found ask Windows again before being added. */
  projectDiscoveryForgetFound: () => call<void>("project_discovery_forget_found", undefined, async () => undefined),
  detectInstalledApps: () => call<InstalledApp[]>("detect_installed_apps", {}, () => fixtureApi.detectInstalledApps()),
  wslScanEnabled: () => call<boolean>("wsl_scan_enabled", {}, () => fixtureApi.wslScanEnabled()),
  setWslScanEnabled: (enabled: boolean) => call<void>("set_wsl_scan_enabled", { enabled }, () => fixtureApi.setWslScanEnabled(enabled)),
  // Which conversations the list shows besides the projects' own: AI apps see exactly that list.
  sessionViewOptionsSet: (loose: boolean, agents: boolean) => call<void>("session_view_options_set", { loose, agents }, async () => undefined),
  sessionPreview: (path: string, reveal = false, options?: { maxBytes?: number; loadFull?: boolean }) =>
    call<SessionPreview>(
      "session_preview",
      { path, reveal, maxBytes: options?.maxBytes, loadFull: options?.loadFull ?? false },
      () => fixtureApi.sessionPreview(path, reveal, options)
    ),
  sessionChangeSet: (path: string) =>
    call<SessionChangeSet>("session_change_set", { path }, () => fixtureApi.sessionChangeSet(path)),
  projectSessionChangeSet: (projectId: number, path: string) =>
    call<SessionChangeSet>("project_session_change_set", { projectId, path }, () => fixtureApi.sessionChangeSet(path)),
  projectGitChangeSet: (projectId: number) =>
    call<SessionChangeSet>("project_git_change_set", { projectId }, () => fixtureApi.projectGitChangeSet(projectId)),
  projectReviewCheckpoint: (projectId: number) =>
    call<ProjectReviewCheckpoint | null>("project_review_checkpoint", { projectId }, async () => null),
  projectReviewCheckpoints: () =>
    call<ProjectReviewCheckpoint[]>("project_review_checkpoints", undefined, async () => []),
  markProjectReviewed: (projectId: number) =>
    call<ProjectReviewCheckpoint>("mark_project_reviewed", { projectId }, async () => ({
      projectId,
      reviewedAt: new Date().toISOString(),
      sessionCutoffMs: Date.now(),
      undatedSessionFingerprint: null,
      gitFingerprint: null,
      gitHead: null
    })),
  projectReviewLedger: (projectId: number, limit = 100) =>
    call<ReviewLedgerEntry[]>("project_review_ledger", { projectId, limit }, async () => []),
  projectRecap: (projectId: number, sessionPaths: string[]) =>
    call<SessionChangeSet>("project_recap", { projectId, sessionPaths }, () => fixtureApi.projectRecap(projectId, sessionPaths)),
  projectReviewReceiptExport: (projectId: number, sessionPaths: string[], scope: "since" | "all", path: string) =>
    call<ExportResult>("project_review_receipt_export", { projectId, sessionPaths, scope, path }, async () => ({
      path,
      bytesWritten: 0
    })),
  duplicateCandidates: (filters: { minSizeBytes?: number; projectId?: number | null; fileKind?: string; currentFileNodeId?: number | null; limit?: number; includeFixtureProjects?: boolean; performanceMode?: PerformanceMode } = {}) =>
    call<DuplicateCandidates>("duplicate_candidates", { filters }, () => fixtureApi.duplicateCandidates(filters)),
  confirmDuplicateGroup: (nodeId: number): Promise<DuplicateConfirmation> =>
    call<DuplicateConfirmation>("confirm_duplicate_group", { nodeId }, () => fixtureApi.confirmDuplicateGroup(nodeId)),
  // On-demand full-hash confirmation as a background job (streams file bytes; cancelable, with
  // progress). Mirrors operationPlanStart/Status/Cancel. Read-only; only runs on explicit request.
  confirmDuplicateGroupStart: (nodeId: number): Promise<string> =>
    call<string>("confirm_duplicate_group_start", { nodeId }, async () => `dup-${nodeId}`),
  confirmDuplicateGroupStatus: (jobId: string): Promise<DuplicateConfirmStatus> =>
    call<DuplicateConfirmStatus>("confirm_duplicate_group_status", { jobId }, async () => {
      const nodeId = Number(jobId.replace("dup-", "")) || 1;
      const result = await fixtureApi.confirmDuplicateGroup(nodeId);
      return {
        jobId,
        state: "completed",
        targetNodeId: nodeId,
        message: "Finished comparing every byte.",
        error: null,
        progress: { checkedFiles: result.checkedFiles, totalFiles: result.checkedFiles, bytesHashed: result.bytesHashed, totalBytes: result.bytesHashed },
        result
      };
    }),
  confirmDuplicateGroupCancel: (jobId: string): Promise<void> =>
    call<void>("confirm_duplicate_group_cancel", { jobId }, async () => undefined),
  projectRecoverableSummary: (projectId: number) =>
    call<RecoverableSummary>("project_recoverable_summary", { projectId }, () => fixtureApi.projectRecoverableSummary(projectId)),
  nodeRecoverableSummary: (nodeId: number) =>
    call<RecoverableSummary>("node_recoverable_summary", { nodeId }, () => fixtureApi.nodeRecoverableSummary(nodeId)),
  operationPlanBuild: (targetNodeId: number, actionLabel: string, performanceMode?: PerformanceMode) =>
    call<OperationPlan>("operation_plan_build", { targetNodeId, actionLabel, performanceMode }, () => fixtureApi.operationPlanBuild(targetNodeId, actionLabel)),
  operationPlanStart: (targetNodeId: number, actionLabel: string, performanceMode?: PerformanceMode) =>
    call<string>("operation_plan_start", { targetNodeId, actionLabel, performanceMode }, async () => `fixture-plan-${targetNodeId}`),
  operationPlanStatus: (jobId: string) =>
    call<PlanPreviewStatus>("operation_plan_status", { jobId }, async () => {
      const targetNodeId = Number(jobId.replace("fixture-plan-", "")) || 1;
      const plan = await fixtureApi.operationPlanBuild(targetNodeId, "Future backup, move, or delete review");
      const report = await fixtureApi.riskReportBuild(plan);
      return {
        jobId,
        state: "completed",
        targetNodeId,
        actionLabel: plan.actionLabel,
        message: "Cleanup check finished.",
        error: null,
        plan,
        report
      };
    }),
  operationPlanCancel: (jobId: string) =>
    call<void>("operation_plan_cancel", { jobId }, async () => undefined),
  riskReportBuild: (plan: OperationPlan, performanceMode?: PerformanceMode) =>
    call<RiskReport>("risk_report_build", { plan, performanceMode }, () => fixtureApi.riskReportBuild(plan)),
  riskReportBuildForTarget: (targetNodeId: number, actionLabel: string, performanceMode?: PerformanceMode) =>
    call<RiskReport>("risk_report_build_for_target", { targetNodeId, actionLabel, performanceMode }, () => fixtureApi.riskReportBuildForTarget(targetNodeId, actionLabel)),
  riskReportExport: (report: RiskReport, path: string) =>
    call<ExportResult>("risk_report_export", { report, path }, () => fixtureApi.riskReportExport(report, path)),
  diagnosticsExport: (path: string) =>
    call<ExportResult>("diagnostics_export", { path }, async () => ({ path, bytesWritten: 0 })),
  recentItemsList: (limit = 20) => call<RecentItem[]>("recent_items_list", { limit }, () => fixtureApi.recentItemsList(limit)),
  pinnedItemsList: () => call<PinnedItem[]>("pinned_items_list", undefined, fixtureApi.pinnedItemsList),
  pinItem: (nodeId: number, itemKind: string, projectId?: number | null) => call<void>("pin_item", { nodeId, itemKind, projectId }, () => fixtureApi.pinItem(nodeId, itemKind, projectId)),
  unpinItem: (nodeId: number, itemKind: string, projectId?: number | null) => call<void>("unpin_item", { nodeId, itemKind, projectId }, () => fixtureApi.unpinItem(nodeId, itemKind, projectId)),
  commentsForNode: (nodeId: number) => call<Comment[]>("comments_for_node", { nodeId }, () => fixtureApi.commentsForNode(nodeId)),
  commentsCountForNode: (nodeId: number) => call<number>("comments_count_for_node", { nodeId }, () => fixtureApi.commentsCountForNode(nodeId)),
  commentAdd: (nodeId: number, body: string) =>
    call<Comment>("comment_add", { nodeId, body }, () => fixtureApi.commentAdd(nodeId, body)),
  commentEdit: (commentId: number, body: string) => call<Comment>("comment_edit", { commentId, body }, () => fixtureApi.commentEdit(commentId, body)),
  commentDelete: (commentId: number) => call<void>("comment_delete", { commentId }, () => fixtureApi.commentDelete(commentId)),
  rootsList: () => call<ScanRoot[]>("roots_list", undefined, fixtureApi.rootsList),
  rootsAdd: (path: string) => call<ScanRoot>("roots_add", { path }, () => fixtureApi.rootsAdd(path)),
  // Explorer: every folder on this PC's drives, with sizes and project colors.
  // Reads names, sizes and dates only. The browser preview shows a small example.
  explorerDrives: () => call<ExplorerDrive[]>("explorer_drives", undefined, async () => exampleExplorerDrives()),
  explorerList: (path: string) => call<ExplorerListing>("explorer_list", { path }, async () => exampleExplorerListing(path)),
  explorerMeasureDrive: (drive: string) => call<ExplorerMeasureProgress>("explorer_measure_drive", { drive }),
  explorerMeasureFolder: (path: string) => call<ExplorerMeasureProgress>("explorer_measure_folder", { path }),
  explorerMeasureAuto: () => call<string[]>("explorer_measure_auto", undefined, async () => []),
  explorerMeasureStatus: () => call<ExplorerMeasureProgress[]>("explorer_measure_status", undefined, async () => []),
  explorerMeasureStop: (drive: string) => call<void>("explorer_measure_stop", { drive }, async () => undefined),
  explorerReveal: (path: string) => call<void>("explorer_reveal", { path }),
  // Refresh: where each project's folder is now. The example projects are always here.
  projectsLocationCheck: () => call<ProjectLocation[]>("projects_location_check", undefined, async () => []),
  projectLocationCheck: (projectId: number) => call<ProjectLocation>("project_location_check", { projectId }),
  projectLocateSuggestions: (projectId: number) => call<string[]>("project_locate_suggestions", { projectId }, async () => []),
  projectFollowMove: (projectId: number) => call<ProjectLocation>("project_follow_move", { projectId }),
  projectRelocateTo: (projectId: number, path: string) => call<ProjectLocation>("project_relocate_to", { projectId, path }),
  rootsSetEnabled: (rootId: number, enabled: boolean) => call<ScanRoot>("roots_set_enabled", { rootId, enabled }, () => fixtureApi.rootsSetEnabled(rootId, enabled)),
  // Remove from Code Hangar. keepNotes is the person's choice for the
  // project's notes and comments: kept, they come back when the same folder is
  // added again; false erases them. Files on disk are never touched.
  rootsUnregister: (rootId: number, keepNotes = true) => call<void>("roots_unregister", { rootId, keepNotes }, () => fixtureApi.rootsUnregister(rootId, keepNotes)),
  projectsUnregister: (projectId: number, keepNotes = true) => call<void>("projects_unregister", { projectId, keepNotes }, () => fixtureApi.projectsUnregister(projectId, keepNotes)),
  projectRemovalSummary: (projectId: number) => call<ProjectRemovalSummary>("project_removal_summary", { projectId }, () => fixtureApi.projectRemovalSummary(projectId)),
  // Kept notes from removed projects that haven't come back (Settings ›
  // Project folders). Listing reads only; a kept note is deleted only when the
  // person asks, one note or every waiting note of one folder.
  keptNotesWaiting: () => optionalCommand<KeptNote[]>("kept_notes_waiting", undefined, () => fixtureApi.keptNotesWaiting()),
  keptNoteDelete: (kind: KeptNote["kind"], id: number) => call<number>("kept_note_delete", { kind, id }, () => fixtureApi.keptNoteDelete(kind, id)),
  keptNotesDeleteFolder: (folderKey: string) => call<number>("kept_notes_delete_folder", { folderKey }, () => fixtureApi.keptNotesDeleteFolder(folderKey)),
  // Start over. keepRecovery carries the Recovery records (moves, backups, past
  // actions) across the restart; false erases them with everything else.
  resetAllProjects: (options: { keepRecovery: boolean }) =>
    call<number>("reset_all_projects", { keepRecovery: options.keepRecovery }, () => fixtureApi.resetAllProjects(options)),
  // A start over still waiting for a restart (usually another program kept
  // Code Hangar's data file open). The browser fixture never has one waiting.
  startOverStatus: () =>
    optionalCommand<StartOverStatus>("start_over_status", undefined, async () => ({ waiting: false, keepRecovery: null })),
  // Cancel start over: withdraws the waiting request and its saved copy of
  // Recovery. Nothing is erased; the data file stays as it is.
  cancelStartOver: () =>
    optionalCommand<StartOverCancelResult>("cancel_start_over", undefined, async () => ({ cancelled: false, keptRecovery: false, recoveryCopyRemoved: false })),
  compactDatabase: () => call<void>("compact_database", undefined, fixtureApi.compactDatabase),
  // The browser preview has no data file, and a build without
  // the command has no suggestion: never an invented number.
  dataFileShrinkSuggestion: () =>
    optionalCommand<ShrinkSuggestion | null>("data_file_shrink_suggestion", undefined, async () => null),
  dataFileShrinkSuggestionDismiss: () =>
    optionalCommand<void>("data_file_shrink_suggestion_dismiss", undefined, async () => undefined),
  // A shrink asked for from the suggestion waits for the next start; Settings shows it
  // with "Don't shrink". The browser preview has no data file, so nothing waits there.
  dataFileShrinkPending: () =>
    optionalCommand<boolean>("data_file_shrink_pending", undefined, async () => false),
  dataFileShrinkWithdraw: () =>
    optionalCommand<void>("data_file_shrink_withdraw", undefined, async () => undefined),
  restartApp: () => call<void>("restart_app", undefined, fixtureApi.restartApp),
  scanStart: (rootIds?: number[], performanceMode?: PerformanceMode) => call<string>("scan_start", { rootIds, performanceMode }, () => fixtureApi.scanStart()),
  scanResumeSubtree: (navId: number, performanceMode?: PerformanceMode) => call<string>("scan_resume_subtree", { navId, performanceMode }, () => fixtureApi.scanResumeSubtree(navId)),
  scanCancel: (jobId: string) => call<void>("scan_cancel", { jobId }, () => fixtureApi.scanCancel(jobId)),
  scanStatus: (jobId: string) => call<ScanStatus>("scan_status", { jobId }, () => fixtureApi.scanStatus(jobId)),
  zonesList: () => call<ProtectedZone[]>("zones_list", undefined, fixtureApi.zonesList),
  securityStatus: () => call<SecurityStatus>("security_status", undefined, fixtureApi.securityStatus),
  mutationModeStatus: () => optionalCommand<boolean>(
    "mutation_mode_status",
    undefined,
    async () => browserMutationAcceptanceEnabled()
  ),
  mutationFinalRemoveEnabled: () => optionalCommand<boolean>("mutation_final_remove_enabled", undefined, async () => false),
  mutationSetFinalRemoveEnabled: (enabled: boolean) => optionalCommand<void>("mutation_set_final_remove_enabled", { enabled }, async () => undefined),
  recoveryPending: () => optionalCommand<RecoveryPending>("recovery_pending", undefined, recoveryPendingUnavailable),
  recoveryResolve: (decision: RecoveryResolveDecision) =>
    call<RecoveryResolveResult>("recovery_resolve", { decision }, () => fixtureApi.recoveryResolve(decision)),
  mutationTokenIssue: (action: "enter_mutation_mode" | "final_remove") =>
    call<MutationTokenResult>("mutation_token_issue", { action }, () => fixtureApi.mutationTokenIssue(action)),
  // purpose "delete" is Review & clean's Back up, then delete: private files are
  // not copied and stay in the project. Without a purpose the arguments are
  // exactly the backup-and-move ones.
  // `unlisted` (the backup of Back up, then delete only): the folders kept as one item the
  // person ticked in the Delete dialog, so the backup covers their files too.
  mutationBackupStart: (plan: OperationPlan, destinationRoot: string, level: "minimal" | "standard" | "full", allowSameVolume: boolean, includeProtected: boolean, token: string, purpose?: MutationBackupPurpose, unlisted?: UnlistedInclude) =>
    call<MutationBackupSummary>(
      "mutation_backup_start",
      purpose && unlisted && (unlisted.rebuildable || unlisted.git || unlisted.caches || unlisted.private || unlisted.protected)
        ? { plan, destinationRoot, level, allowSameVolume, includeProtected, token, purpose, unlisted }
        : purpose
          ? { plan, destinationRoot, level, allowSameVolume, includeProtected, token, purpose }
          : { plan, destinationRoot, level, allowSameVolume, includeProtected, token },
      () => fixtureApi.mutationBackupStart(plan, destinationRoot, level, allowSameVolume, includeProtected, token, purpose)
    ),
  mutationMoveStart: (plan: OperationPlan, holdingRoot: string, verifiedBackupId: number, includeProtected: boolean, token: string) =>
    call<MutationMoveSummary>("mutation_move_start", { plan, holdingRoot, verifiedBackupId, includeProtected, token }, () => fixtureApi.mutationMoveStart(plan, holdingRoot, verifiedBackupId, includeProtected, token)),
  // Read-only check of the recovery folder the person just picked, before the
  // move confirmation. Rejects with the plain reason it can't be used (for
  // example, it's on another drive). Changes nothing and needs no permission.
  mutationRecoveryFolderCheck: (plan: OperationPlan, holdingRoot: string) =>
    optionalCommand<void>("mutation_recovery_folder_check", { plan, holdingRoot }, async () => undefined),
  // Polled while a backup or move is in flight, and while a Delete check lists
  // ticked folders kept as one item (phases listing, checking, rechecking);
  // mutationCancelCurrent stops either. `optionalCommand` so a build without
  // the mutation feature (where the command is not registered) reports
  // "nothing running" instead of erroring on every poll tick.
  mutationProgressStatus: () =>
    optionalCommand<MutationProgress | null>("mutation_progress_status", undefined, async () => null),
  mutationCancelCurrent: () =>
    optionalCommand<void>("mutation_cancel_current", undefined, async () => undefined),
  mutationPreviewProtected: (plan: OperationPlan) =>
    call<MutationProtectedPreview>("mutation_preview_protected", { plan }, () => fixtureApi.mutationPreviewProtected(plan)),
  mutationRestoreStart: (entryId: number, token: string) =>
    call<MutationRestoreSummary>("mutation_restore_start", { entryId, token }, () => fixtureApi.mutationRestoreStart(entryId, token)),
  // Read-only check of the folder the person just picked for Restore to another
  // folder…, before the confirmation. Rejects with the plain reason it can't be
  // used (for example, it's on another drive). Changes nothing and needs no permission.
  mutationRestoreFolderCheck: (entryId: number, destinationRoot: string) =>
    optionalCommand<void>("mutation_restore_folder_check", { entryId, destinationRoot }, async () => undefined),
  mutationRestoreToFolderStart: (entryId: number, destinationRoot: string, token: string) =>
    call<MutationRestoreSummary>("mutation_restore_to_folder_start", { entryId, destinationRoot, token }, () => fixtureApi.mutationRestoreToFolderStart(entryId, destinationRoot, token)),
  // Read-only: every file of one Recovery group still in the recovery folder, on
  // every page. Restore all then restores each one through mutationRestoreStart.
  mutationRestorableEntries: (scope: RestorableEntriesScope) =>
    call<MutationRestorableEntries>("mutation_restorable_entries", { scope }, () => fixtureApi.mutationRestorableEntries(scope)),
  // Restore all: one Windows question for the exact list. Returns a batch approval
  // that mutationRestoreStart accepts once for each listed file.
  mutationRestoreBatchApprove: (entryIds: number[]) =>
    call<string>("mutation_restore_batch_approve", { entryIds }, async () => "restore-batch-fixture"),
  mutationFinalRemoveStart: (entryId: number, token: string) =>
    call<MutationFinalRemoveSummary>("mutation_final_remove_start", { entryId, token }, () => fixtureApi.mutationFinalRemoveStart(entryId, token)),
  mutationFinalRemovePreview: (scope: FinalRemoveScope) =>
    finalRemoveBatchCommand<FinalRemoveBatchPreview>(
      "mutation_final_remove_preview",
      { scope },
      () => fixtureApi.mutationFinalRemovePreview(scope)
    ),
  mutationFinalRemoveConfirm: (previewId: string, previewDigest: string, selectedTopologyGroupIds: string[]) =>
    finalRemoveBatchCommand<FinalRemoveConfirmationToken>(
      "mutation_final_remove_confirm",
      { previewId, previewDigest, selectedTopologyGroupIds },
      () => fixtureApi.mutationFinalRemoveConfirm(previewId, previewDigest, selectedTopologyGroupIds)
    ),
  mutationFinalRemoveBatchStart: (request: FinalRemoveBatchStart) =>
    finalRemoveBatchCommand<FinalRemoveBatchStartSummary>(
      "mutation_final_remove_batch_start",
      { request },
      () => fixtureApi.mutationFinalRemoveBatchStart(request)
    ),
  mutationFinalRemoveBatchStatus: (jobId: string) =>
    finalRemoveBatchCommand<FinalRemoveBatchStatus>(
      "mutation_final_remove_batch_status",
      { jobId },
      () => fixtureApi.mutationFinalRemoveBatchStatus(jobId)
    ),
  mutationFinalRemoveBatchStop: (jobId: string) =>
    finalRemoveBatchCommand<void>(
      "mutation_final_remove_batch_stop",
      { jobId },
      () => fixtureApi.mutationFinalRemoveBatchStop(jobId)
    ),
  mutationRecoveryDashboard: () => hasTauri()
    ? optionalCommand<MutationRecoveryDashboard>(
        "mutation_recovery_dashboard",
        undefined,
        mutationRecoveryDashboardUnavailable
      )
    : call<MutationRecoveryDashboard>(
        "mutation_recovery_dashboard",
        undefined,
        () => fixtureApi.mutationRecoveryDashboard()
      ),
  mutationActivityLog: (
    limit = 50, storedBeforeId: number | null = null,
    backupBeforeId: number | null = null, operationBeforeId: number | null = null
  ) => optionalCommand<MutationActivityLog>(
    "mutation_activity_log", { limit, storedBeforeId, backupBeforeId, operationBeforeId }, mutationActivityUnavailable
  ),
  mutationLockInspectPath: (path: string) =>
    call<MutationLockInspection>("mutation_lock_inspect_path", { path }, () => fixtureApi.mutationLockInspectPath(path)),
  // Review & clean › Delete: check → confirm → start. Each step is
  // bound to the backend's reviewed list (previewId + digest), one mode and the
  // exact count shown. The renderer may request these commands; native Windows
  // questions remain the authority boundaries for link-hold approval and the final delete.
  // `pastLinkHold` asks to use an existing local approval to check past the hold.
  // `linkHoldApproval` is the backend-issued one-shot capability from the exact check. It only
  // opens a default-No native question; native Yes plus a fresh backend match records approval.
  // Ordinary and automatic rechecks never send it (AI Connector).
  // `unlisted`: the folders the scan keeps as one item (node_modules, .git and the like) the
  // person ticked; the backend lists them now and checks their files one by one, reporting
  // through mutationProgressStatus. Stop (mutationCancelCurrent) answers blocker "stopped".
  mutationDeleteCheck: (plan: OperationPlan, mode: ReviewDeleteMode, backupId: number | null = null, pastLinkHold = false, unlisted?: UnlistedInclude, linkHoldApproval?: LinkHoldApprovalCapability) =>
    refuseExampleProjectDelete(plan) ?? desktopOnlyCommand<DeleteCheck>(
      "mutation_delete_check",
      {
        request: {
          plan,
          mode,
          backupId,
          ...(pastLinkHold ? { pastLinkHold } : {}),
          ...(unlisted && (unlisted.rebuildable || unlisted.git || unlisted.caches || unlisted.private || unlisted.protected) ? { unlisted } : {}),
          ...(linkHoldApproval ? { linkHoldApproval } : {})
        }
      },
      reviewDeleteFixture(() => fixtureApi.mutationDeleteCheck(plan, mode, backupId)),
      REVIEW_DELETE_UNAVAILABLE
    ),
  mutationDeleteConfirm: (request: DeleteConfirmRequest) =>
    desktopOnlyCommand<DeleteGrant>(
      "mutation_delete_confirm",
      {
        previewId: request.previewId,
        digest: request.digest,
        mode: request.mode,
        shownCount: request.shownCount,
        acknowledged: request.acknowledged
      },
      reviewDeleteFixture(() => fixtureApi.mutationDeleteConfirm(request)),
      REVIEW_DELETE_UNAVAILABLE
    ),
  // Blocking, like mutationMoveStart: poll mutationProgressStatus ("delete" or
  // "recycle") and stop with mutationCancelCurrent while it runs.
  mutationDeleteStart: (request: DeleteStartRequest) =>
    desktopOnlyCommand<DeleteSummary>(
      "mutation_delete_start",
      { grant: request.grant, previewId: request.previewId, digest: request.digest, mode: request.mode },
      reviewDeleteFixture(() => fixtureApi.mutationDeleteStart(request)),
      REVIEW_DELETE_UNAVAILABLE
    ),
  // Read-only check of the folder picked for Back up, then delete, before anything is copied.
  // `unlistedBytes`: the ticked folders kept as one item, counted in the space needed.
  mutationBackupFolderCheck: (plan: OperationPlan, destination: string, unlistedBytes?: number) =>
    refuseExampleProjectDelete(plan) ?? desktopOnlyCommand<BackupFolderCheck>(
      "mutation_backup_folder_check",
      unlistedBytes ? { plan, destination, unlistedBytes } : { plan, destination },
      reviewDeleteFixture(() => fixtureApi.mutationBackupFolderCheck(plan, destination)),
      REVIEW_DELETE_UNAVAILABLE
    ),
  // Opens File Explorer at a backup folder. The path comes from Code Hangar's own
  // records, never from the screen.
  mutationBackupFolderReveal: (backupId: number) =>
    desktopOnlyCommand<void>(
      "mutation_backup_folder_reveal",
      { backupId },
      async () => {
        throw new Error("Showing the backup folder works only in the Code Hangar app, not in this browser preview.");
      },
      "This version of Code Hangar can't show the backup folder. Nothing changed."
    ),
  mutationRecycleBinOpen: () =>
    desktopOnlyCommand<void>(
      "mutation_recycle_bin_open",
      undefined,
      async () => {
        throw new Error("Opening the Recycle Bin works only in the Code Hangar app, not in this browser preview.");
      },
      "This version of Code Hangar can't open the Recycle Bin. Nothing changed."
    ),
  // Recovery › Backups › Delete backup…: check (read-only), then start with the
  // digest of the facts shown, how many only-copy files the "I understand" tick
  // was for (0 without a tick) and a fresh one-use permission. Only a person in
  // the app reaches these commands.
  mutationDeleteBackupCheck: (backupId: number) =>
    backupDeleteCommand<BackupDeleteFacts>("mutation_delete_backup_check", { backupId }),
  mutationDeleteBackupStart: (backupId: number, digest: string, acknowledgedOnlyCopyFiles: number, token: string) =>
    backupDeleteCommand<BackupDeleteSummary>("mutation_delete_backup_start", { backupId, digest, acknowledgedOnlyCopyFiles, token }),
  // "Forget this backup": only when its list of files is gone; Windows asks first
  // and nothing is deleted. `acknowledgedOnlyCopyFiles` is the "I understand" tick for
  // the deleted files whose only copy is this backup (0 when there are none).
  mutationDeleteBackupForget: (backupId: number, digest: string, acknowledgedOnlyCopyFiles: number) =>
    backupDeleteCommand<BackupForgotten>("mutation_delete_backup_forget", { backupId, digest, acknowledgedOnlyCopyFiles }),
  // Read-only: where the items of one Recycle Bin send are now.
  mutationRecycleStatus: (operationId: number) =>
    desktopOnlyCommand<RecycleStatusCount[]>(
      "mutation_recycle_status",
      { operationId },
      reviewDeleteFixture(() => fixtureApi.mutationRecycleStatus(operationId)),
      RECYCLE_STATUS_UNAVAILABLE
    ),
  appRemovalsList: () =>
    optionalCommand<PersistedAppRemoval[]>("app_removals_list", {}, async () => []),
  appRemovalRestore: (id: string) =>
    optionalCommand<void>("app_removal_restore", { id }, async () => undefined),
  // Local/Connector editions only: write manually edited text back to an inventoried file.
  // AI-selected suggestions use an opaque backend proposal command instead.
  // Returns the EXACT prior file content (read server-side) so Undo restores the true original,
  // never a size-capped UI snapshot.
  fileEditPreview: (nodeId: number, content: string, expectedContent?: string) =>
    optionalCommand<FileEditPreview>("file_edit_preview", { nodeId, content, expectedContent }, () => editingAcceptanceFallback(() => editingFixtureApi.fileEditPreview(nodeId, content, expectedContent))),
  /** Turn on editing for one project: Windows asks once; the person's own reviewed saves there then don't ask again. */
  editingSessionStart: (projectId: number) =>
    optionalCommand<void>("editing_session_start", { projectId }, async () => undefined),
  /** Editing is off again: the next save anywhere asks Windows first. */
  editingSessionEnd: () =>
    optionalCommand<void>("editing_session_end", {}, async () => undefined),
  writeFileContent: (nodeId: number, content: string, origin: "manual" | "restore" = "manual", expectedContent?: string, reviewedAfterHash?: string) =>
    optionalCommand<string>("write_file_content", { nodeId, content, origin, expectedContent, reviewedAfterHash }, () => editingAcceptanceFallback(() => editingFixtureApi.writeFileContent(nodeId, content, origin, expectedContent, reviewedAfterHash))),
  // One page of a file's previous versions, newest first. A file keeps every version (no limit),
  // so pass the last id of a page as beforeId to read the next one.
  editSnapshotsForNode: (nodeId: number, limit = 20, beforeId?: number) =>
    optionalCommand<EditSnapshotSummary[]>("edit_snapshots_for_node", { nodeId, limit, beforeId: beforeId ?? null }, () => browserMutationAcceptanceEnabled() ? editingFixtureApi.editSnapshotsForNode(nodeId, limit, beforeId) : Promise.resolve([])),
  editSnapshotRestore: (snapshotId: number, reviewedCurrentHash?: string) =>
    optionalCommand<EditSnapshotRestoreResult>("edit_snapshot_restore", { snapshotId, reviewedCurrentHash }, () => editingAcceptanceFallback(() => editingFixtureApi.editSnapshotRestore(snapshotId, reviewedCurrentHash))),
  editSnapshotCompare: (snapshotId: number) =>
    optionalCommand<EditSnapshotComparison>("edit_snapshot_compare", { snapshotId }, () => editingAcceptanceFallback(() => editingFixtureApi.editSnapshotCompare(snapshotId))),
  // Recovery: previous versions kept by Start over that no listed file leads to (read-only),
  // and deleting one (its record and Code Hangar's own saved copy, never a project file).
  unlinkedPreviousVersions: () =>
    optionalCommand<UnlinkedPreviousVersion[]>("edit_snapshots_unlinked", undefined, () => fixtureApi.unlinkedPreviousVersions()),
  deleteUnlinkedPreviousVersion: (snapshotId: number) =>
    optionalCommand<UnlinkedPreviousVersionDeleted>("edit_snapshot_delete_unlinked", { snapshotId }, () => fixtureApi.deleteUnlinkedPreviousVersion(snapshotId)),
  // Settings: previous versions of project files (count, space) and deleting the ones chosen,
  // every one of a project or those older than a number of days. Never a project file.
  projectVersionsSummary: () =>
    optionalCommand<ProjectVersionsSummary>("project_versions_summary", undefined, () => fixtureApi.projectVersionsSummary()),
  deleteProjectVersions: (projectId: number | null, olderThanDays: number | null) =>
    optionalCommand<ProjectVersionsCleanup>("project_versions_delete", { projectId, olderThanDays }, () => fixtureApi.deleteProjectVersions(projectId, olderThanDays)),
  editableValues: (nodeId: number) =>
    optionalCommand<EditableValueSet>("editable_values", { nodeId }, () => editingAcceptanceFallback(() => editingFixtureApi.editableValues(nodeId))),
  previewValueEdit: (nodeId: number, request: ValueEditRequest) =>
    optionalCommand<FileEditPreview>("preview_value_edit", { nodeId, request }, () => editingAcceptanceFallback(() => editingFixtureApi.previewValueEdit(nodeId, request))),
  applyValueEdit: (nodeId: number, request: ValueEditRequest, reviewedAfterHash: string) =>
    optionalCommand<ValueEditResult>("apply_value_edit", { nodeId, request, reviewedAfterHash }, () => editingAcceptanceFallback(() => editingFixtureApi.applyValueEdit(nodeId, request, reviewedAfterHash))),
  staticCorrectionCheck: (nodeId: number) =>
    optionalCommand<CorrectionStaticCheckReport>("static_correction_check", { nodeId }, async () => ({
      nodeId,
      projectId: 0,
      path: "",
      status: "passed",
      checks: [{ id: "fixture", label: "Quick check", status: "not_applicable", detail: "The quick check isn't available here. Nothing was checked." }],
      checkedAt: new Date().toISOString(),
      executedProjectCode: false
    })),
  projectChecksDetect: (projectId: number) =>
    optionalCommand<ProjectCheckDefinition[]>("project_checks_detect", { projectId }, async () => []),
  projectCheckApprove: (projectId: number, checkId: string, fingerprint: string) =>
    optionalCommand<ProjectCheckDefinition>("project_check_approve", { projectId, checkId, fingerprint }, async () => { throw new Error("Project tests aren't available here. Nothing was run."); }),
  projectCheckRevoke: (projectId: number, checkId: string) =>
    optionalCommand<boolean>("project_check_revoke", { projectId, checkId }, async () => false),
  projectCheckRun: (projectId: number, nodeId: number, checkId: string, fingerprint: string) =>
    optionalCommand<ControlledCheckRun>("project_check_run", { projectId, nodeId, checkId, fingerprint }, async () => { throw new Error("Project tests aren't available here. Nothing was run."); }),
  removeProjectFromApps: (projectId: number) =>
    optionalCommand<PersistedAppRemoval | null>("remove_project_from_apps", { projectId }, async () => null),
  projectContextSummary: (projectId: number) =>
    call<ProjectContextSummary>("project_context_summary", { projectId }, async () => ({
      kinds: [],
      readmeTitle: null,
      readmeExcerpt: null,
      runCommands: [],
      manifestFiles: [],
      markdownFiles: [],
    })),
  // Windows opens every folder picker where the last one closed, so the backup picker
  // opened in the recovery folder and the other way round. Each picker (by its title)
  // starts in the folder last chosen in it instead. `place` stands for a title that names
  // a project.
  async pickFolder(title = "Choose a folder", place = title): Promise<string | null> {
    if (!hasTauri()) return null;
    const defaultPath = lastFolder(place);
    const result = await open({ directory: true, multiple: false, title, ...(defaultPath ? { defaultPath } : {}) });
    if (typeof result !== "string") return null;
    rememberFolder(place, result);
    return result;
  },
  async pickReportPath(): Promise<string | null> {
    if (!hasTauri()) return null;
    const result = await save({
      title: "Save the cleanup check report",
      defaultPath: "codehangar-cleanup-check.json",
      filters: [{ name: "JSON", extensions: ["json"] }]
    });
    return typeof result === "string" ? result : null;
  },
  async pickReviewReceiptPath(): Promise<string | null> {
    if (!hasTauri()) return null;
    const result = await save({
      title: "Save a summary to share",
      defaultPath: "code-hangar-review-summary.html",
      filters: [{ name: "HTML", extensions: ["html"] }]
    });
    return typeof result === "string" ? result : null;
  },
  async pickDiagnosticsPath(): Promise<string | null> {
    if (!hasTauri()) return null;
    const result = await save({
      title: "Save a support file",
      defaultPath: "code-hangar-support-file.json",
      filters: [{ name: "JSON", extensions: ["json"] }]
    });
    return typeof result === "string" ? result : null;
  }
};

// Explorer's browser-preview example: a made-up drive, never this PC's.
function exampleExplorerDrives(): ExplorerDrive[] {
  return [{
    letter: "C:", path: "C:\\", label: "Example drive", fileSystem: "NTFS", connection: "internal",
    totalBytes: 512 * 1024 ** 3, freeBytes: 180 * 1024 ** 3, measuredAt: new Date().toISOString(),
    measuredBytes: 332 * 1024 ** 3, measuredFiles: 412_000, measureComplete: true, measuring: null
  }];
}

function exampleExplorerListing(path: string): ExplorerListing {
  const base = path.replace(/[\\/]+$/, "");
  const folder = (name: string, gb: number, mark: ExplorerListing["mark"] = "none", projectId: number | null = null) => ({
    name, path: `${base}\\${name}`, kind: "folder" as const, bytes: Math.round(gb * 1024 ** 3), files: Math.round(gb * 900), folders: Math.round(gb * 40),
    newestMs: Date.now() - 86_400_000, sizeSource: "measured" as const, mark, projectId
  });
  const entries = base.length <= 2
    ? [folder("Users", 210, "containsProject"), folder("Windows", 38), folder("Program Files", 31), folder("Projects", 22, "containsProject"), folder("Games", 18)]
    : [folder("example-app", 3.4, "project", 1), folder("old-experiment", 1.2, "looksLikeProject"), folder("Downloads", 9.5), folder("Videos", 6.1),
      { name: "notes.txt", path: `${base}\\notes.txt`, kind: "file" as const, bytes: 2048, files: null, folders: null, newestMs: Date.now(), sizeSource: "file" as const, mark: "none" as const, projectId: null }];
  return {
    path: base.length <= 2 ? `${base}\\` : base,
    parent: base.length <= 2 ? null : base.slice(0, base.lastIndexOf("\\")) || null,
    totalBytes: entries.reduce((sum, entry) => sum + (entry.bytes ?? 0), 0),
    mark: "none", projectId: null, entries, moreCount: 0, moreBytes: 0, unknownCount: 0, driveMeasured: true
  };
}
