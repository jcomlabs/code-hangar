import type { CSSProperties, MouseEvent, MutableRefObject, PointerEvent as ReactPointerEvent } from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { AlertTriangle, ChevronLeft, ChevronRight, Eye, FileDiff, FileText, Files, Folder, FolderOpen, HardDrive, Home, LockKeyhole, LockOpen, MessageSquare, Network, Pencil, Pin, PinOff, RefreshCcw, Search, SlidersHorizontal, TerminalSquare } from "lucide-react";

import { api } from "../api";
import { ConceptHelp } from "../BeginnerHelp";
import type { CliShortcutState, ContextFile, DashboardSummary, FilePreview, FolderExplanation, GraphMap, GraphMapExpansionState, NavItem, NodeRelationships, ProjectScanState, ProjectSummary, SessionDiscoveryCandidate } from "../types";
import { formatOptionalBytes } from "../ui";
import { projectViewLabel } from "../workspaceRoute";
import { ProjectConnectionsHome, ProjectContextHome, ProjectSessionsHome, ProjectSpaceHome, type FileContextMenuHandler, type ProjectScanAction, type SessionContextMenuHandler } from "./ProjectHomeViews";
import { ProjectCliShortcut } from "./ProjectCliShortcut";
import { RecapView, type RecapDetailLayer } from "./RecapView";
import { ProjectFileTree } from "./project-center/FileTree";
import { FolderOverviewPane } from "./project-center/FolderOverviewPane";
import { PreviewPane } from "./project-center/PreviewPane";
import { TabStrip } from "./project-center/TabStrip";
import { ReaderFind, type ReaderFindHandle } from "./project-center/ReaderFind";
import { readerPositionKey, useReaderPosition } from "./project-center/readerPosition";
import { markdownDocumentLink, prepareMarkdownOutline, scrollToMarkdownFragment, type MarkdownOutlineEntry } from "./project-center/markdownReader";
import "./project-center/markdown-reader.css";
import type { EditorBinding, OpenTab, PreviewMode, ProjectView, TreePage } from "./project-center/types";

export type { OpenTab, PreviewMode, ProjectView, TreePage } from "./project-center/types";
export { projectSidebarSummaryLabel } from "../projectSidebarSummary";

export function valueEditorAvailable(preview: FilePreview | null, editorAvailable: boolean): boolean {
  if (!preview || !editorAvailable) return false;
  return /\.(json|toml|js|jsx|mjs|cjs|ts|tsx|py|pyw|rs|go|c|h|cc|cpp|cxx|hpp|java|kt|kts|cs|css|scss)$/i.test(preview.path);
}

export function projectSelectionRequiredCopy(view: "space" | "connections" | "sessions") {
  const labels = {
    space: "disk space",
    connections: "file links",
    sessions: "AI conversations"
  } as const;
  return `Choose a project to see its ${labels[view]}.`;
}

export function projectContextScanAction({
  project,
  scanState,
  canRescanProject,
  onRescanProject,
  onOpenScanFolders
}: {
  project: ProjectSummary | null;
  scanState: ProjectScanState | null;
  canRescanProject: boolean;
  onRescanProject: () => void;
  onOpenScanFolders: () => void;
}): ProjectScanAction | null {
  if (!project || scanState === null || scanState === "scanned") return null;
  if (canRescanProject) {
    return {
      kind: "scan",
      label: scanState === "scanning" ? "Scanning project" : "Re-scan project",
      help: scanState === "scanning"
        ? `Code Hangar is scanning ${project.name} now. Its file list updates when the scan finishes.`
        : `Scan ${project.name} again to update its file list. A scan reads names, sizes and dates, and the text of project docs for Search inside files. It never changes your files.`,
      disabled: scanState === "scanning",
      onSelect: onRescanProject
    };
  }
  return {
    kind: "folders",
    label: "Open Project folders",
    help: `Open Settings › Project folders to check the folder for ${project.name} before scanning it again. Your files don't change.`,
    disabled: false,
    onSelect: onOpenScanFolders
  };
}

/** The docs listed in Project docs when one of them was opened, in the order shown. */
export interface ProjectDocsTrail {
  projectId: number;
  docs: { nodeId: number; displayName: string }[];
}

export function projectDocsTrailFrom(projectId: number, docs: ContextFile[]): ProjectDocsTrail | null {
  const own = docs
    .filter((doc) => doc.projectId === projectId)
    .map((doc) => ({ nodeId: doc.nodeId, displayName: doc.displayName }));
  return own.length > 1 ? { projectId, docs: own } : null;
}

/** Where the open file sits in that list, for the "Project docs · 2 of 6 ·
 * Previous · Next" bar. Null when the open file isn't one of those docs, so the
 * bar only follows a doc that was opened from Project docs (or from this bar). */
export function projectDocsTrailPosition(trail: ProjectDocsTrail | null, preview: Pick<FilePreview, "nodeId" | "projectId"> | null) {
  if (!trail || !preview || preview.projectId !== trail.projectId) return null;
  const index = trail.docs.findIndex((doc) => doc.nodeId === preview.nodeId);
  if (index < 0) return null;
  return {
    position: index + 1,
    total: trail.docs.length,
    previous: trail.docs[index - 1] ?? null,
    next: trail.docs[index + 1] ?? null
  };
}

/** Context already owns the recommended-file queue, so a second guide rail only
 * repeats the same actions and starves the reading surface at narrower widths. */
export function shouldShowGuideRail(_projectView: ProjectView, _hasProject: boolean): boolean {
  return false;
}

/** A direct Explorer/file-association preview is already useful even while its
 * project tree is still loading. Never replace that document with the project
 * spinner or a tree-load error; those states belong beside the preview. */
export function projectLoadOverlayStatus(
  loadStatus: "idle" | "loading" | "ready" | "error",
  projectView: ProjectView,
  hasPreview: boolean
) {
  if (projectView === "files" && hasPreview) return null;
  return loadStatus === "loading" || loadStatus === "error" ? loadStatus : null;
}

export function ProjectLoadState({
  status,
  projectName,
  error,
  onRetry
}: {
  status: "loading" | "error";
  projectName: string | null;
  error?: string | null;
  onRetry?: () => void;
}) {
  return (
    <div className={`project-load-state ${status}`} role={status === "error" ? "alert" : "status"} aria-live="polite">
      {status === "loading" ? <RefreshCcw className="spin" size={22} /> : <AlertTriangle size={22} />}
      <strong>{status === "loading" ? `Opening ${projectName ?? "project"}…` : `Couldn't open ${projectName ?? "this project"}`}</strong>
      <p>{status === "loading" ? "Reading its file list and project docs. You can keep working." : error ?? "Code Hangar couldn't read what it saved about this project. Your files are fine."}</p>
      {status === "error" && onRetry ? <button className="action-button" type="button" data-help="Try opening this project again. Nothing on disk changes." onClick={onRetry}>Try again</button> : null}
    </div>
  );
}

export function NarrowProjectEscape({
  onOverview,
  onAddProjects
}: {
  onOverview: () => void;
  onAddProjects: () => void;
}) {
  return (
    <section className="narrow-project-escape" aria-label="Project navigation options">
      <div>
        <strong>No project open</strong>
        <span>The project list is hidden at this window size. Go to Overview to pick one, or add projects.</span>
      </div>
      <div className="narrow-project-escape-actions">
        <button className="secondary-button compact" type="button" data-help="Go to Overview, where you can pick a project." onClick={onOverview}>
          <Home size={15} aria-hidden="true" />
          Overview
        </button>
        <button className="action-button compact" type="button" data-help="Add project folders so Code Hangar can find and scan them." onClick={onAddProjects}>
          <FolderOpen size={15} aria-hidden="true" />
          Add projects
        </button>
      </div>
    </section>
  );
}

export function ProjectCenterView({
  projectView,
  setProjectView,
  selectedProject,
  selectedProjectId,
  cliShortcutAvailable,
  cliShortcut,
  cliShortcutBusy,
  onOpenProjectCli,
  onManageCliTools,
  preview,
  folderExplanation,
  previewMode,
  setPreviewMode,
  editor,
  togglePin,
  selectedPinned,
  tabs,
  draggedTabNodeId,
  tabDropTargetNodeId,
  showTabMenu,
  suppressNextTabClickRef,
  openNode,
  openNodeInTree,
  startTabPointerDrag,
  closeTab,
  loadStatus,
  loadError,
  loadProjectData,
  contentGridStyle,
  rootTreeItems,
  expandedTree,
  treePages,
  treeLoading,
  toggleExpandedTree,
  loadTreeChildren,
  continueSubtreeScan,
  explainFolder,
  showTreeMenu,
  showFileMenu,
  showSessionMenu,
  zoneShowProtectedMetadata,
  startTreeResize,
  contextFiles,
  projectOverlapWarning,
  selectedFootprint,
  projectScanState,
  projectStateLabel,
  canRescanProject,
  onRescanProject,
  onOpenScanFolders,
  projectSessions,
  onOpenSession,
  onFindSessions,
  relationships,
  relationshipsMembership,
  relationshipsLoading,
  graphMap,
  graphMapLoading,
  graphMapError,
  graphMapExpansion,
  onExpandGraphMap,
  onPauseGraphMap,
  onContinueGraphMap,
  onRescanOutOfDate,
  scanningRootIds,
  revealPreview,
  zoneAllowSensitiveReveal,
  openProtectedSettings,
  setStatusText,
  onExplainSelection,
  onFileMutated,
  changesUnlocked,
  onRequestChangeAccess,
  onRelockChanges,
  onOverview,
  onAddProjects,
  connectorBuild = false,
  recapDetailLayer,
  onUndoAiSession,
  hiddenBehindViewer = false
}: {
  projectView: ProjectView;
  setProjectView: (view: ProjectView) => void;
  selectedProject: ProjectSummary | null;
  selectedProjectId: number | null;
  /** The "open a tool here" shortcut: only the editions that can start a program have it. */
  cliShortcutAvailable: boolean;
  cliShortcut: CliShortcutState | null;
  cliShortcutBusy: boolean;
  onOpenProjectCli: (projectId: number, toolId?: string | null) => void;
  onManageCliTools: () => void;
  preview: FilePreview | null;
  folderExplanation: FolderExplanation | null;
  previewMode: PreviewMode;
  setPreviewMode: (mode: PreviewMode) => void;
  editor: EditorBinding;
  togglePin: () => void;
  selectedPinned: boolean;
  tabs: OpenTab[];
  draggedTabNodeId: number | null;
  tabDropTargetNodeId: number | null;
  showTabMenu: (tab: OpenTab, event: MouseEvent<HTMLElement>) => void;
  suppressNextTabClickRef: MutableRefObject<boolean>;
  openNode: (nodeId: number) => void;
  openNodeInTree: (nodeId: number, projectId?: number | null) => void | Promise<boolean | void>;
  startTabPointerDrag: (tab: OpenTab, event: ReactPointerEvent<HTMLButtonElement>) => void;
  closeTab: (nodeId: number) => void;
  loadStatus: "idle" | "loading" | "ready" | "error";
  loadError: string | null;
  loadProjectData: (projectId: number) => void;
  contentGridStyle: CSSProperties;
  rootTreeItems: NavItem[];
  expandedTree: Set<number>;
  treePages: Record<string, TreePage>;
  treeLoading: Set<string>;
  toggleExpandedTree: (navId: number) => void;
  loadTreeChildren: (parentNavId: number | null, options?: { append?: boolean; offset?: number }) => void | Promise<unknown>;
  continueSubtreeScan: (navId: number) => void;
  explainFolder: (item: NavItem) => void;
  showTreeMenu: (item: NavItem, event: MouseEvent<HTMLElement>) => void;
  showFileMenu: FileContextMenuHandler;
  showSessionMenu: SessionContextMenuHandler;
  zoneShowProtectedMetadata: boolean;
  startTreeResize: (event: ReactPointerEvent<HTMLDivElement> | MouseEvent<HTMLDivElement>) => void;
  contextFiles: ContextFile[];
  projectOverlapWarning: string | null;
  selectedFootprint: DashboardSummary["largestProjects"][number] | null;
  projectScanState: (project: ProjectSummary) => ProjectScanState;
  projectStateLabel: (state: ProjectScanState) => string;
  canRescanProject: boolean;
  onRescanProject: () => void;
  onOpenScanFolders: () => void;
  projectSessions: SessionDiscoveryCandidate[];
  onOpenSession: (session: SessionDiscoveryCandidate) => void;
  onFindSessions: () => void;
  relationships: NodeRelationships | null;
  relationshipsMembership: string | null;
  relationshipsLoading: boolean;
  graphMap: GraphMap | null;
  graphMapLoading: boolean;
  graphMapError: string | null;
  graphMapExpansion: GraphMapExpansionState;
  onExpandGraphMap: () => void;
  onPauseGraphMap: () => void;
  onContinueGraphMap: () => void;
  /** File links: re-scans the project folders whose links may be out of date. */
  onRescanOutOfDate?: (scanRootIds: number[]) => void;
  /** File links: folders being scanned now, so the notice doesn't offer to re-scan them. */
  scanningRootIds?: readonly number[];
  revealPreview: () => void;
  zoneAllowSensitiveReveal: boolean;
  openProtectedSettings: () => void;
  setStatusText: (value: string) => void;
  onExplainSelection?: (event: MouseEvent<HTMLElement>) => void;
  onFileMutated: (nodeId: number) => void | Promise<void>;
  changesUnlocked: boolean;
  /** Turns editing on for this project, then opens the mode that was pressed. */
  onRequestChangeAccess: (mode: "edit" | "values") => void;
  onRelockChanges: () => void;
  onOverview: () => void;
  onAddProjects: () => void;
  /** True only in the AI Connector edition; gates the optional AI summary and comments hint. */
  connectorBuild?: boolean;
  recapDetailLayer?: RecapDetailLayer;
  onUndoAiSession?: (nodeId: number, sessionId: string) => Promise<boolean | void>;
  /** True while the Viewer covers this (hidden) workspace: its Find must not take Ctrl+F. */
  hiddenBehindViewer?: boolean;
}) {
  const previewSurfaceRef = useRef<HTMLElement>(null);
  const readerFindRef = useRef<ReaderFindHandle>(null);
  const readerFindEnabled = projectView === "files" && preview?.state === "ready" && (previewMode === "rendered" || previewMode === "source");
  const [outline, setOutline] = useState<MarkdownOutlineEntry[]>([]);
  const linkRequestRef = useRef(0);
  const documentKey = `${projectView}:${preview?.projectId ?? ""}:${preview?.nodeId ?? ""}`;
  const currentDocumentRef = useRef(documentKey);
  const pendingFragmentRef = useRef<{ origin: string; nodeId: number; projectId: number; fragment: string; request: number } | null>(null);
  const positionKey = readerPositionKey(preview, previewMode, projectView === "files" && selectedProject?.id === preview?.projectId);
  const skipPositionRestore = useCallback(() => {
    const pending = pendingFragmentRef.current;
    return Boolean(pending && pending.nodeId === preview?.nodeId && pending.projectId === preview?.projectId);
  }, [preview?.nodeId, preview?.projectId]);
  useReaderPosition(previewSurfaceRef, positionKey, preview, skipPositionRestore);

  // "Project docs · 2 of 6 · Next" follows a doc opened from Project docs. Opening
  // any file outside that list (from the tree, a link or another project) ends it.
  const [docsTrail, setDocsTrail] = useState<ProjectDocsTrail | null>(null);
  const previewNodeId = preview?.nodeId ?? null;
  const previewProjectId = preview?.projectId ?? null;
  useEffect(() => {
    if (previewNodeId === null || previewProjectId === null) return;
    const shown = { nodeId: previewNodeId, projectId: previewProjectId };
    setDocsTrail((current) => current && !projectDocsTrailPosition(current, shown) ? null : current);
  }, [previewNodeId, previewProjectId]);
  const docsTrailPosition = projectView === "files" ? projectDocsTrailPosition(docsTrail, preview) : null;
  const openFromProjectDocs = (nodeId: number, projectId: number, docs?: ContextFile[]) => {
    setDocsTrail(docs ? projectDocsTrailFrom(projectId, docs) : null);
    void openNodeInTree(nodeId, projectId);
  };

  useEffect(() => {
    currentDocumentRef.current = documentKey;
    return () => { linkRequestRef.current += 1; };
  }, [documentKey]);

  useEffect(() => {
    const document = projectView === "files" && previewMode === "rendered" && preview?.state === "ready"
      ? previewSurfaceRef.current?.querySelector<HTMLElement>(".markdown-preview")
      : null;
    setOutline(document ? prepareMarkdownOutline(document) : []);
    const pending = pendingFragmentRef.current;
    if (!pending || !preview) return;
    const reachedTarget = pending.nodeId === preview.nodeId && pending.projectId === preview.projectId;
    if (!reachedTarget) {
      if (documentKey !== pending.origin) pendingFragmentRef.current = null;
      return;
    }
    if (!document) {
      if (preview.state !== "ready") pendingFragmentRef.current = null;
      return;
    }
    // Wait until the outline's toolbar has been laid out before positioning the
    // destination. The pending identity prevents an older link from taking focus.
    const frame = requestAnimationFrame(() => {
      if (pendingFragmentRef.current !== pending || !document.isConnected) return;
      pendingFragmentRef.current = null;
      if (!scrollToMarkdownFragment(document, pending.fragment)) {
        setStatusText(`Opened ${preview.displayName}, but it has no section called #${pending.fragment}.`);
      }
    });
    return () => cancelAnimationFrame(frame);
  }, [documentKey, preview, previewMode, projectView, setStatusText]);

  async function followDocumentLink(target: string, link?: HTMLElement) {
    if (!preview) return;
    const request = ++linkRequestRef.current;
    pendingFragmentRef.current = null;
    const origin = documentKey;
    const { path, fragment } = markdownDocumentLink(target);
    const document = previewSurfaceRef.current?.querySelector<HTMLElement>(".markdown-preview");
    // A link that leads nowhere is also marked where it was clicked, not only in the
    // status bar (live walk 19 Nov: easy to miss down there).
    const broken = (message: string, note: string) => {
      setStatusText(message);
      if (link?.isConnected) {
        link.dataset.brokenLink = note;
        link.title = message;
      }
    };
    if (!path) {
      if (fragment !== null && document && !scrollToMarkdownFragment(document, fragment)) {
        broken(`This document has no section called #${fragment}.`, "No such section");
      }
      return;
    }
    try {
      const nodeId = await api.resolveLocalLink(preview.projectId, preview.nodeId, path);
      if (request !== linkRequestRef.current || currentDocumentRef.current !== origin) return;
      if (!nodeId) {
        broken(`Couldn't follow the link: ${path} isn't a file in this project.`, "Not found");
        return;
      }
      if (fragment !== null && nodeId === preview.nodeId && document) {
        if (!scrollToMarkdownFragment(document, fragment)) broken(`This document has no section called #${fragment}.`, "No such section");
        return;
      }
      if (fragment !== null) {
        pendingFragmentRef.current = { origin, nodeId, projectId: preview.projectId, fragment, request };
      }
      const opened = await openNodeInTree(nodeId, preview.projectId);
      if (opened === false && pendingFragmentRef.current?.request === request) pendingFragmentRef.current = null;
    } catch (error) {
      if (pendingFragmentRef.current?.request === request) pendingFragmentRef.current = null;
      if (request === linkRequestRef.current && currentDocumentRef.current === origin) {
        setStatusText(`Couldn't open the link: ${error instanceof Error ? error.message : String(error)}`);
      }
    }
  }

  const hasPreview = Boolean(preview);
  const hasValues = valueEditorAvailable(preview, editor.available);
  const fileDisplayPath = preview?.displayPath ?? folderExplanation?.displayPath ?? "Files";
  const fileDisplayName = preview?.displayName ?? folderExplanation?.displayName ?? "Browse files";
  const selectedProjectScanState = selectedProject ? projectScanState(selectedProject) : null;
  const selectedProjectScanAction = projectContextScanAction({
    project: selectedProject,
    scanState: selectedProjectScanState,
    canRescanProject,
    onRescanProject,
    onOpenScanFolders
  });
  const guideSolo = projectView !== "files";
  const loadOverlayStatus = projectLoadOverlayStatus(loadStatus, projectView, Boolean(preview));
  return (
    <>
      <nav className="project-workspace-nav" aria-label="Project workspace" data-tour="tour-workspace-tabs">
        <button className={projectView === "context" ? "active" : ""} type="button" onClick={() => setProjectView("context")} data-help="Read the files that explain this project, such as README, AGENTS.md, CLAUDE.md, docs and rules.">
          <FileText size={15} /> Project docs
        </button>
        <button className={projectView === "recap" ? "active" : ""} type="button" onClick={() => setProjectView("recap")} data-help="See what your AI tools changed in this project, from their conversations and from Git. Nothing is run.">
          <FileDiff size={15} /> What changed
        </button>
        <button className={projectView === "files" ? "active" : ""} type="button" onClick={() => setProjectView("files")} data-help="Browse this project's files and folders and read any text file. Opening a file only reads it.">
          <Files size={15} /> Files
        </button>
        <button className={projectView === "space" ? "active" : ""} type="button" onClick={() => setProjectView("space")} data-help="See how much space this project takes on disk, and whether its scan finished.">
          <HardDrive size={15} /> Disk space
        </button>
        <button className={projectView === "connections" ? "active" : ""} type="button" onClick={() => setProjectView("connections")} data-help="See which files link to which: workflows, models, caches, broken links and the links of the open file. Nothing leaves this PC.">
          <Network size={15} /> File links
        </button>
        <button className={projectView === "sessions" ? "active" : ""} type="button" onClick={() => setProjectView("sessions")} data-help="See the AI conversations that worked in this project's folder. Opening one only reads it.">
          <MessageSquare size={15} /> AI conversations
        </button>
      </nav>
      <div className={`viewer-header ${projectView === "files" ? "" : "project-viewer-crumb"}`}>
        {!selectedProject ? (
          <NarrowProjectEscape onOverview={onOverview} onAddProjects={onAddProjects} />
        ) : null}
        <div>
          <div className="breadcrumb">{selectedProject?.name ?? "No project"} / {projectView === "files" ? fileDisplayPath : projectViewLabel(projectView)}</div>
          {projectView === "files" ? <h1>{fileDisplayName}</h1> : null}
        </div>
        {projectView === "files" && hasPreview ? <div className="viewer-actions">
          <ConceptHelp concept="source" />
          <div className="viewer-mode-actions" role="group" aria-label="File view mode">
            <button className={`segmented ${hasPreview && previewMode === "rendered" ? "active" : ""}`} type="button" disabled={!hasPreview} onClick={() => setPreviewMode("rendered")} data-help={hasPreview ? "Show this file formatted, the way it's meant to be read." : "Open a file first to switch views."}>
              <Eye size={15} />
              Rendered
            </button>
            <button className={`segmented ${hasPreview && previewMode === "source" ? "active" : ""}`} type="button" disabled={!hasPreview} onClick={() => setPreviewMode("source")} data-help={hasPreview ? "Show this file's plain text, with line numbers." : "Open a file first to switch views."}>
              <TerminalSquare size={15} />
              Source
            </button>
            {hasValues && changesUnlocked ? (
              <button className={`segmented ${previewMode === "values" ? "active" : ""}`} type="button" onClick={() => setPreviewMode("values")} data-help="Change one setting in this file, such as a text, number, colour or on/off value. You see the change before it's saved.">
                <SlidersHorizontal size={15} />
                Values
              </button>
            ) : null}
            {editor.available && changesUnlocked ? (
              <button className={`segmented ${previewMode === "edit" ? "active" : ""}`} type="button" onClick={() => setPreviewMode("edit")} data-help="Edit this file's text. Your changes stay unsaved until you press Review change and save them. Nothing is written by itself.">
                <Pencil size={15} />
                Edit text{editor.dirty ? " ●" : ""}
              </button>
            ) : null}
            {/* Editing is off: the same two buttons stay visible with a lock, and
                turning editing on opens the one that was pressed. */}
            {hasValues && !changesUnlocked ? (
              <button className="segmented locked" type="button" onClick={() => onRequestChangeAccess("values")} aria-label="Values (editing is off)" data-help="Editing is off for this project. Click to turn it on, then change one setting in this file.">
                <LockKeyhole size={15} />
                Values
              </button>
            ) : null}
            {editor.available && !changesUnlocked ? (
              <button className="segmented locked" type="button" onClick={() => onRequestChangeAccess("edit")} aria-label="Edit text (editing is off)" data-help="Editing is off for this project. Click to turn it on and edit this file's text.">
                <LockKeyhole size={15} />
                Edit text{editor.dirty ? " ●" : ""}
              </button>
            ) : null}
            {/* Not editable yet, for a reason the person can act on or wait for:
                the button stays visible, off, with that reason. */}
            {!editor.available && editor.pendingReason ? (
              <button className="segmented locked" type="button" disabled aria-label="Edit text (not available yet)" data-help={editor.pendingReason}>
                <LockKeyhole size={15} />
                Edit text
              </button>
            ) : null}
          </div>
          {readerFindEnabled ? <button className="toolbar-button" type="button" onClick={() => readerFindRef.current?.open()} data-help="Find text in this file (Ctrl+F). Enter and Shift+Enter move between matches.">
            <Search size={15} /> Find
          </button> : null}
          {editor.available && changesUnlocked ? (
            <button className="toolbar-button viewer-lock-action changes-unlocked" type="button" onClick={onRelockChanges} data-help="Turn off editing for this project. Any unsaved changes are kept, and nothing is written.">
              <LockOpen size={15} />
              Turn off editing
            </button>
          ) : null}
          <button className="icon-button" type="button" onClick={togglePin} disabled={!preview} aria-label={selectedPinned ? "Unpin file" : "Pin file"} data-help={selectedPinned ? "Remove this file from Pinned in the sidebar." : "Pin this file so it's one click away in the sidebar."}>
            {selectedPinned ? <PinOff size={16} /> : <Pin size={16} />}
          </button>
        </div> : projectView === "files" && folderExplanation ? (
          <span className="viewer-subject-kind"><Folder size={15} />Folder overview</span>
        ) : null}
        {/* The project's own shortcut, last in the row so it stays at the far right on every
            one of the six project tabs, and in the same place whether or not a file is open. */}
        {selectedProject ? (
          <ProjectCliShortcut
            available={cliShortcutAvailable}
            state={cliShortcut}
            busy={cliShortcutBusy}
            onOpen={(toolId) => onOpenProjectCli(selectedProject.id, toolId)}
            onManage={onManageCliTools}
          />
        ) : null}
      </div>

      {projectView === "files" ? (
        <TabStrip
          tabs={tabs}
          activeNodeId={preview?.nodeId ?? null}
          draggedTabNodeId={draggedTabNodeId}
          tabDropTargetNodeId={tabDropTargetNodeId}
          showTabMenu={showTabMenu}
          suppressNextTabClick={() => {
            if (!suppressNextTabClickRef.current) return false;
            suppressNextTabClickRef.current = false;
            return true;
          }}
          openNode={openNode}
          startTabPointerDrag={startTabPointerDrag}
          closeTab={closeTab}
        />
      ) : null}

      {loadOverlayStatus === "loading" ? (
        <ProjectLoadState status="loading" projectName={selectedProject?.name ?? null} />
      ) : loadOverlayStatus === "error" ? (
        <ProjectLoadState
          status="error"
          projectName={selectedProject?.name ?? null}
          error={loadError}
          onRetry={() => selectedProjectId ? void loadProjectData(selectedProjectId) : undefined}
        />
      ) : (
        <div className={`content-grid ${guideSolo ? "guide-grid-solo" : "file-grid"}`} style={contentGridStyle}>
          {projectView === "files" ? (
            <ProjectFileTree
              rootTreeItems={rootTreeItems}
              activeNodeId={preview?.nodeId ?? null}
              expandedTree={expandedTree}
              treePages={treePages}
              treeLoading={treeLoading}
              toggleExpandedTree={toggleExpandedTree}
              loadTreeChildren={loadTreeChildren}
              continueSubtreeScan={continueSubtreeScan}
              explainFolder={explainFolder}
              showTreeMenu={showTreeMenu}
              showProtectedMetadata={zoneShowProtectedMetadata}
              openNode={openNodeInTree}
            />
          ) : null}
          {projectView === "files" ? (
            <div
              className="tree-preview-resizer"
              role="separator"
              aria-label="Resize file tree"
              aria-orientation="vertical"
              data-help="Drag to resize the file tree."
              onMouseDown={startTreeResize}
            />
          ) : null}
          <article
            ref={previewSurfaceRef}
            className="preview-surface"
            data-reader-position-key={positionKey ?? undefined}
            tabIndex={readerFindEnabled ? 0 : undefined}
            role={readerFindEnabled ? "region" : undefined}
            aria-label={readerFindEnabled ? `Document content: ${preview?.displayName}` : undefined}
            data-help={readerFindEnabled ? `Reading ${preview?.displayName}. Page Up, Page Down, Home and End scroll. Code Hangar remembers where you were until you close it.` : preview ? `Showing ${preview.displayName}.` : "Open a file from the tree or from Project docs to read it here."}
            onClick={(event) => {
              const target = event.target as HTMLElement;
              const link = target.closest<HTMLElement>('[data-local-path], .markdown-preview a[href^="#"]');
              if (!link || !preview) return;
              event.preventDefault();
              const localPath = link.dataset.localPath ?? link.getAttribute("href");
              if (localPath == null) return;
              void followDocumentLink(localPath, link);
            }}
          >
            <ReaderFind ref={readerFindRef} surfaceRef={previewSurfaceRef} enabled={readerFindEnabled && !hiddenBehindViewer} contentRevision={preview} />
            {projectView === "files" && previewMode === "rendered" && outline.length > 0 ? (
              <details className="markdown-reader-outline" key={documentKey}>
                <summary data-help="Jump to a heading in this document. Nothing leaves Code Hangar.">
                  On this page <span>{outline.length} {outline.length === 1 ? "section" : "sections"}</span>
                </summary>
                <nav aria-label="Document outline">
                  {outline.map((heading) => (
                    <button key={heading.id} type="button" style={{ "--heading-depth": heading.level - 1 } as CSSProperties} data-help={`Jump to ${heading.text} in this document.`} onClick={(event) => {
                      event.currentTarget.closest("details")?.removeAttribute("open");
                      void followDocumentLink(`#${encodeURIComponent(heading.id)}`);
                    }}>
                      {heading.text}
                    </button>
                  ))}
                </nav>
              </details>
            ) : null}
            {docsTrailPosition && docsTrail ? (
              <nav className="project-docs-trail" aria-label="Project docs reading list">
                <button type="button" onClick={() => setProjectView("context")} data-help="Go back to the list of project docs. Nothing changes.">
                  <ChevronLeft size={14} aria-hidden="true" /> Project docs
                </button>
                <span>{docsTrailPosition.position} of {docsTrailPosition.total}</span>
                {docsTrailPosition.previous ? (
                  <button
                    className="project-docs-trail-previous"
                    type="button"
                    onClick={() => void openNodeInTree(docsTrailPosition.previous!.nodeId, docsTrail.projectId)}
                    aria-label={`Previous project doc: ${docsTrailPosition.previous.displayName}`}
                    data-help={`Open the previous project doc, ${docsTrailPosition.previous.displayName}. Opening it only reads it.`}
                  >
                    <ChevronLeft size={14} aria-hidden="true" /> Previous
                  </button>
                ) : null}
                {docsTrailPosition.next ? (
                  <button
                    className="project-docs-trail-next"
                    type="button"
                    onClick={() => void openNodeInTree(docsTrailPosition.next!.nodeId, docsTrail.projectId)}
                    data-help={`Open the next project doc, ${docsTrailPosition.next.displayName}. Opening it only reads it.`}
                  >
                    Next: <span>{docsTrailPosition.next.displayName}</span> <ChevronRight size={14} aria-hidden="true" />
                  </button>
                ) : (
                  <span className="project-docs-trail-next">Last project doc</span>
                )}
              </nav>
            ) : null}
            {projectView === "context" ? (
              <ProjectContextHome
                project={selectedProject}
                files={contextFiles}
                scanState={selectedProjectScanState}
                scanAction={selectedProjectScanAction}
                overlapWarning={projectOverlapWarning}
                onOpen={openFromProjectDocs}
                onContextMenu={showFileMenu}
                onOpenFiles={() => setProjectView("files")}
                connectorBuild={connectorBuild}
              />
            ) : projectView === "recap" && selectedProject ? (
              <RecapView projectId={selectedProject.id} sessions={projectSessions} onOpenSession={onOpenSession} onSessionContextMenu={showSessionMenu} DetailLayer={recapDetailLayer} />
            ) : projectView === "recap" ? (
              <div className="empty-state">Choose a project to see what changed.</div>
            ) : projectView === "space" && selectedProject ? (
              <ProjectSpaceHome
                project={selectedProject}
                footprint={selectedFootprint}
                scanState={selectedProject ? projectScanState(selectedProject) : null}
                scanAction={selectedProjectScanAction}
                formatOptionalBytes={formatOptionalBytes}
                projectStateLabel={projectStateLabel}
              />
            ) : projectView === "space" ? (
              <div className="empty-state">{projectSelectionRequiredCopy("space")}</div>
            ) : projectView === "connections" && selectedProject ? (
              <ProjectConnectionsHome
                preview={preview}
                relationships={relationships}
                relationshipsMembership={relationshipsMembership}
                relationshipsLoading={relationshipsLoading}
                graphMap={graphMap}
                graphMapLoading={graphMapLoading}
                graphMapError={graphMapError}
                graphMapExpansion={graphMapExpansion}
                onExpandGraphMap={onExpandGraphMap}
                onPauseGraphMap={onPauseGraphMap}
                onContinueGraphMap={onContinueGraphMap}
                onRescanOutOfDate={onRescanOutOfDate}
                scanningRootIds={scanningRootIds}
                onOpen={(nodeId, projectId) => void openNodeInTree(nodeId, projectId)}
                onContextMenu={showFileMenu}
              />
            ) : projectView === "connections" ? (
              <div className="empty-state">{projectSelectionRequiredCopy("connections")}</div>
            ) : projectView === "sessions" && selectedProject ? (
              <ProjectSessionsHome
                key={selectedProjectId ?? "no-project"}
                projectId={selectedProjectId}
                sessions={projectSessions}
                onOpenSession={onOpenSession}
                onContextMenu={showSessionMenu}
                onFindSessions={onFindSessions}
              />
            ) : projectView === "sessions" ? (
              <div className="empty-state">{projectSelectionRequiredCopy("sessions")}</div>
            ) : projectView === "files" && !selectedProject ? (
              <div className="empty-state">Choose or add a project to browse its files.</div>
            ) : preview ? (
              <PreviewPane preview={preview} onReveal={revealPreview} canReveal={zoneAllowSensitiveReveal} onOpenProtectedSettings={openProtectedSettings} onContextMenu={onExplainSelection} editing={changesUnlocked && previewMode === "edit"} valuesEditing={changesUnlocked && previewMode === "values"} changeAuthorized={changesUnlocked} editor={editor} onFileMutated={onFileMutated} setStatusText={setStatusText} onUndoAiSession={onUndoAiSession} onOpenRecap={() => setProjectView("recap")} onRequestEditing={() => (changesUnlocked ? setPreviewMode("edit") : onRequestChangeAccess("edit"))} />
            ) : folderExplanation ? (
              <FolderOverviewPane folder={folderExplanation} />
            ) : (
              <div className="empty-state">Choose a file from the tree, or from Project docs, to read it here.</div>
            )}
          </article>
        </div>
      )}
    </>
  );
}
