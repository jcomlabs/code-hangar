export type RightPaneView = "inspector" | "dashboard" | "search" | "orphans" | "duplicates" | "organize" | "plan" | "activity" | "roots" | "zones";
export type PrimaryView = "project" | "overview" | "discover" | "review" | "recovery" | "settings";
export type ProjectView = "context" | "recap" | "files" | "space" | "connections" | "sessions";
export type DiscoverView = "projects" | "search" | "lost" | "assets" | "duplicates" | "organize";
export type SettingsView = "appearance" | "learning" | "folders" | "protection" | "models" | "connector" | "advanced";

export interface WorkspaceRoute {
  primaryView: PrimaryView;
  projectView: ProjectView;
  discoverView: DiscoverView;
  settingsView: SettingsView;
  rightPaneView: RightPaneView;
  selectedProjectId: number | null;
}

/** Stable identity for one indexed file in navigation history. A physical node
 * may belong to overlapping projects, so nodeId alone is not sufficient. */
export interface FileHistoryEntry {
  nodeId: number;
  projectId: number;
}

/** A physical node can be inventoried by more than one overlapping project.
 * Any UI cache derived from navigation context must therefore use both ids. */
export function fileMembershipKey(projectId: number, nodeId: number) {
  return `${projectId}:${nodeId}`;
}

export function sameFileHistoryEntry(
  left: Pick<FileHistoryEntry, "nodeId" | "projectId">,
  right: Pick<FileHistoryEntry, "nodeId" | "projectId">
) {
  return left.nodeId === right.nodeId && left.projectId === right.projectId;
}

export function shouldRecordFileHistoryEntry(
  current: Pick<FileHistoryEntry, "nodeId" | "projectId"> | null,
  next: Pick<FileHistoryEntry, "nodeId" | "projectId">
) {
  return current !== null
    && current.nodeId > 0
    && current.projectId > 0
    && !sameFileHistoryEntry(current, next);
}

export function appendFileHistoryEntry(
  stack: FileHistoryEntry[],
  current: Pick<FileHistoryEntry, "nodeId" | "projectId"> | null,
  next: Pick<FileHistoryEntry, "nodeId" | "projectId">,
  limit = 50
) {
  if (!current || !shouldRecordFileHistoryEntry(current, next)) return stack;
  const boundedLimit = Math.max(0, Math.floor(limit));
  if (boundedLimit === 0) return [];
  return [
    ...stack,
    { nodeId: current.nodeId, projectId: current.projectId }
  ].slice(-boundedLimit);
}

export type StartupDestination = "overview" | "last-workspace";
export type StartupPaneMode = "open" | "remember" | "collapsed";

/** Settings › Appearance & startup › When you open a document › Project sidebar. */
export type DocumentSidebarChoice = "hide" | "keep";
/** Settings › Appearance & startup › When you open a document › Details panel. */
export type DocumentDetailsChoice = "keep" | "close";

export interface StartupPreferences {
  destination: StartupDestination;
  leftPane: StartupPaneMode;
  rightPane: StartupPaneMode;
  /** "hide" (default, the behaviour before this choice existed): the project sidebar
   * makes room while a document is open in Files. "keep": it stays as it is. */
  documentSidebar: DocumentSidebarChoice;
  /** "keep" (default): the Details panel stays as it is. "close": it closes while a
   * document is open in Files, and closes again for each document opened. */
  documentDetails: DocumentDetailsChoice;
}

export const INITIAL_WORKSPACE_ROUTE: WorkspaceRoute = {
  primaryView: "overview",
  projectView: "context",
  discoverView: "projects",
  settingsView: "appearance",
  rightPaneView: "dashboard",
  selectedProjectId: null
};

export const DEFAULT_STARTUP_PREFERENCES: StartupPreferences = {
  destination: "overview",
  leftPane: "open",
  rightPane: "remember",
  documentSidebar: "hide",
  documentDetails: "keep"
};

const PRIMARY_VIEWS: readonly PrimaryView[] = ["project", "overview", "discover", "review", "recovery", "settings"];
const PROJECT_VIEWS: readonly ProjectView[] = ["context", "recap", "files", "space", "connections", "sessions"];
const DISCOVER_VIEWS: readonly DiscoverView[] = ["projects", "search", "lost", "assets", "duplicates", "organize"];
const SETTINGS_VIEWS: readonly SettingsView[] = ["appearance", "learning", "folders", "protection", "models", "connector", "advanced"];
const RIGHT_PANE_VIEWS: readonly RightPaneView[] = ["inspector", "dashboard", "search", "orphans", "duplicates", "organize", "plan", "activity", "roots", "zones"];
const STARTUP_PANE_MODES: readonly StartupPaneMode[] = ["open", "remember", "collapsed"];

function allowed<T extends string>(values: readonly T[], value: unknown): value is T {
  return typeof value === "string" && (values as readonly string[]).includes(value);
}

export function normalizeStartupPreferences(value: unknown): StartupPreferences {
  if (!value || typeof value !== "object") return { ...DEFAULT_STARTUP_PREFERENCES };
  const candidate = value as Partial<StartupPreferences>;
  return {
    destination: candidate.destination === "last-workspace" ? "last-workspace" : "overview",
    leftPane: allowed(STARTUP_PANE_MODES, candidate.leftPane) ? candidate.leftPane : DEFAULT_STARTUP_PREFERENCES.leftPane,
    rightPane: allowed(STARTUP_PANE_MODES, candidate.rightPane) ? candidate.rightPane : DEFAULT_STARTUP_PREFERENCES.rightPane,
    // Saved before these choices existed: they load as the defaults, which keep the
    // earlier behaviour.
    documentSidebar: candidate.documentSidebar === "keep" ? "keep" : DEFAULT_STARTUP_PREFERENCES.documentSidebar,
    documentDetails: candidate.documentDetails === "close" ? "close" : DEFAULT_STARTUP_PREFERENCES.documentDetails
  };
}

export function parseWorkspaceRoute(value: unknown): WorkspaceRoute | null {
  if (!value || typeof value !== "object") return null;
  const candidate = value as Partial<WorkspaceRoute>;
  const selectedProjectId = candidate.selectedProjectId;
  if (!allowed(PRIMARY_VIEWS, candidate.primaryView)
    || !allowed(PROJECT_VIEWS, candidate.projectView)
    || !allowed(DISCOVER_VIEWS, candidate.discoverView)
    || !allowed(SETTINGS_VIEWS, candidate.settingsView)
    || !allowed(RIGHT_PANE_VIEWS, candidate.rightPaneView)
    || !(selectedProjectId === null || (Number.isInteger(selectedProjectId) && Number(selectedProjectId) > 0))) {
    return null;
  }
  return {
    primaryView: candidate.primaryView,
    projectView: candidate.projectView,
    discoverView: candidate.discoverView,
    settingsView: candidate.settingsView,
    rightPaneView: candidate.rightPaneView,
    selectedProjectId: selectedProjectId as number | null
  };
}

function startupPaneCollapsed(mode: StartupPaneMode, stored: boolean | undefined) {
  if (mode === "open") return false;
  if (mode === "collapsed") return true;
  return Boolean(stored);
}

/** Defaults keep the project sidebar visible while preserving the Inspector's
 * previous state. Settings can override either choice for the next launch. */
export function startupPaneCollapse(
  stored?: { left?: boolean; right?: boolean },
  preferences: StartupPreferences = DEFAULT_STARTUP_PREFERENCES
) {
  return {
    left: startupPaneCollapsed(preferences.leftPane, stored?.left),
    right: startupPaneCollapsed(preferences.rightPane, stored?.right)
  };
}

export function startupWorkspaceRoute(
  preferences: StartupPreferences,
  stored: WorkspaceRoute | null,
  availableProjectIds: readonly number[]
): WorkspaceRoute {
  if (preferences.destination === "overview" || !stored) {
    return { ...INITIAL_WORKSPACE_ROUTE };
  }
  const projectExists = stored.selectedProjectId === null || availableProjectIds.includes(stored.selectedProjectId);
  if (projectExists) return { ...stored };
  if (stored.primaryView === "project" || stored.primaryView === "review") {
    return { ...INITIAL_WORKSPACE_ROUTE };
  }
  return { ...stored, selectedProjectId: null };
}

export function sameWorkspaceRoute(left: WorkspaceRoute, right: WorkspaceRoute): boolean {
  return left.primaryView === right.primaryView
    && left.projectView === right.projectView
    && left.discoverView === right.discoverView
    && left.settingsView === right.settingsView
    && left.rightPaneView === right.rightPaneView
    && left.selectedProjectId === right.selectedProjectId;
}

export function shouldRecordWorkspaceRoute(
  current: WorkspaceRoute,
  planned: WorkspaceRoute,
  recordCurrent = false
): boolean {
  return recordCurrent || !sameWorkspaceRoute(current, planned);
}

/**
 * Whether the project sidebar is collapsed. This is the one place that hides it when a
 * document opens: every way of opening one (Project docs, the file tree, search results,
 * links in a document, Quick open, Ctrl+K, File Explorer, a tab, the last workspace)
 * shows it in Files, and Files hides the sidebar unless the person chose "Leave it as
 * it is" (`documentSidebar: "keep"`).
 */
export function projectSidebarCollapsedForLayout(
  primaryView: PrimaryView,
  projectView: ProjectView,
  manuallyCollapsed: boolean,
  projectFocusActive: boolean,
  compactWindow: boolean,
  documentSidebar: DocumentSidebarChoice = DEFAULT_STARTUP_PREFERENCES.documentSidebar
): boolean {
  if (manuallyCollapsed) return true;
  if (!projectFocusActive) return false;
  if (primaryView === "review") return true;
  return primaryView === "project" && (compactWindow || (projectView === "files" && documentSidebar === "hide"));
}

/** Said in the status bar when opening a document is what hid the sidebar (owner decision of 2026-11-27). */
export const SIDEBAR_HIDDEN_FOR_DOCUMENT_NOTE = "The sidebar is hidden to make room. The arrow on the left edge shows it again.";

/**
 * Whether opening a document now would hide a sidebar that is showing. Every open path
 * shows the document in the project's Files view, so this asks the same rule the layout
 * uses (`projectSidebarCollapsedForLayout`) about that view. A sidebar already hidden,
 * "Leave it as it is", and a running tour (which keeps the sidebar) all answer no.
 */
export function documentOpenHidesSidebar(
  sidebarCollapsedNow: boolean,
  tourActive: boolean,
  manuallyCollapsed: boolean,
  projectFocusActive: boolean,
  compactWindow: boolean,
  documentSidebar: DocumentSidebarChoice
): boolean {
  if (sidebarCollapsedNow || tourActive) return false;
  return projectSidebarCollapsedForLayout("project", "files", manuallyCollapsed, projectFocusActive, compactWindow, documentSidebar);
}

/**
 * The status text for a document just opened, with the sidebar sentence when the open hid
 * it. The sentence goes first: the status bar cuts long text at the end, and the way back
 * to the sidebar is the part the person can't see anywhere else.
 */
export function statusWithSidebarNote(status: string, sidebarWasHidden: boolean): string {
  if (!sidebarWasHidden) return status;
  const sentence = /[.!?…]$/.test(status) ? status : `${status}.`;
  return `${SIDEBAR_HIDDEN_FOR_DOCUMENT_NOTE} ${sentence}`;
}

export function focusedFileStatusIsRelevant(
  primaryView: PrimaryView,
  projectView: ProjectView,
  sessionPreviewOpen: boolean
): boolean {
  return primaryView === "project"
    && !sessionPreviewOpen
    && (projectView === "context" || projectView === "files");
}

export function projectViewPrefersWideCanvas(projectView: ProjectView): boolean {
  return projectView === "recap" || projectView === "space" || projectView === "connections" || projectView === "sessions";
}

export function workspaceCenterPaneIsCramped(
  windowWidth: number,
  leftPaneWidth: number,
  rightPaneWidth: number,
  minimumCenterWidth = 600
): boolean {
  const usableWindowWidth = Math.max(0, windowWidth);
  const reservedPaneWidth = Math.max(0, leftPaneWidth) + Math.max(0, rightPaneWidth);
  return usableWindowWidth - reservedPaneWidth < Math.max(0, minimumCenterWidth);
}

/**
 * Whether the Details panel closes by itself in this project view, until the person
 * opens it again: in a cramped window and in the wide views.
 */
export function projectInspectorAutoCollapses(
  projectView: ProjectView,
  compactWindow: boolean
): boolean {
  return compactWindow || projectViewPrefersWideCanvas(projectView);
}

/**
 * Whether the Details panel is collapsed. `closedForDocument` is set only when a document
 * is OPENED with "Details panel: Close it" (`applyDocumentOpenLayout` in App.tsx) and
 * cleared when the person shows the panel again, so clicking the Files tab never closes
 * it, and a panel reopened while reading stays open until the next document opens
 * (22v review). It never touches the person's own hide, which "As I left it" remembers.
 */
export function projectInspectorCollapsedForLayout(
  primaryView: PrimaryView,
  projectView: ProjectView,
  manuallyCollapsed: boolean,
  autoCollapsedInspectorExpanded: boolean,
  compactWindow: boolean,
  closedForDocument = false
): boolean {
  if (primaryView === "review") return true;
  if (primaryView !== "project") return false;
  const autoCollapse = projectInspectorAutoCollapses(projectView, compactWindow);
  return manuallyCollapsed
    || (autoCollapse && !autoCollapsedInspectorExpanded)
    || (closedForDocument && projectView === "files");
}

/**
 * What opening a document does to the side bars, given the two choices. Every path
 * that opens a document calls `applyDocumentOpenLayout` in App.tsx, which applies this.
 * The sidebar itself follows from the Files view (`projectSidebarCollapsedForLayout`);
 * with "Close it", each document opened closes the Details panel, even after the person
 * opened it for the previous one.
 */
export function documentOpenLayout(preferences: Pick<StartupPreferences, "documentSidebar" | "documentDetails">) {
  return {
    sidebarHidesInFiles: preferences.documentSidebar === "hide",
    closeDetails: preferences.documentDetails === "close"
  };
}

export function projectInspectorHostsAiExplain(
  isProjectLayout: boolean,
  rightPaneView: RightPaneView,
  rightPaneCollapsed: boolean,
  aiExplainDocked: boolean
): boolean {
  return aiExplainDocked
    && isProjectLayout
    && rightPaneView === "inspector"
    && !rightPaneCollapsed;
}

/**
 * One naming table for every destination. The top navigation, the section
 * sub-navigation, page titles, status texts and the command palette all use
 * these words, so one place cannot be called three different names.
 */
export const SECTION_LABELS = {
  projects: "Projects",
  review: "Review & clean",
  recovery: "Recovery",
  settings: "Settings"
} as const;

export function workspaceRouteStatusText(route: { primaryView: PrimaryView; projectView?: ProjectView; discoverView?: DiscoverView; settingsView?: SettingsView }) {
  switch (route.primaryView) {
    case "overview":
      return `${SECTION_LABELS.projects} opened.`;
    case "project":
      return `Project opened: ${projectViewLabel(route.projectView ?? "context")}.`;
    case "review":
      return `${SECTION_LABELS.review} opened.`;
    case "recovery":
      return `${SECTION_LABELS.recovery} opened.`;
    case "discover":
      return `${discoverViewLabel(route.discoverView ?? "projects")} opened.`;
    case "settings":
      return `${SECTION_LABELS.settings} opened: ${settingsViewLabel(route.settingsView ?? "appearance")}.`;
    default:
      return "Code Hangar opened.";
  }
}

export function projectViewLabel(view: ProjectView) {
  switch (view) {
    case "context":
      return "Project docs";
    case "recap":
      return "What changed";
    case "space":
      return "Disk space";
    case "connections":
      return "File links";
    case "sessions":
      return "AI conversations";
    case "files":
    default:
      return "Files";
  }
}

/** Sub-navigation name of a Projects or Review & clean tool. */
export function discoverViewLabel(view: DiscoverView) {
  switch (view) {
    case "projects":
      return "Find projects";
    case "search":
      return "Search inside files";
    case "lost":
      return "Forgotten projects";
    case "assets":
      return "Files with no known links";
    case "duplicates":
      return "Duplicate files";
    case "organize":
      return "Storage overview";
  }
}

/** Settings tab name, as shown in the Settings sub-navigation. */
export function settingsViewLabel(view: SettingsView) {
  switch (view) {
    case "folders":
      return "Project folders";
    case "protection":
      return "Protected files";
    case "appearance":
      return "Appearance & startup";
    case "learning":
      return "Help & tutorials";
    case "connector":
      return "AI assistance";
    case "models":
      return "This setting has moved";
    case "advanced":
      return "System";
  }
}
