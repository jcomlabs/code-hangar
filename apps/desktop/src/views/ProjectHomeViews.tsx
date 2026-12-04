import { lazy, Suspense, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { MouseEvent } from "react";
import { AlertTriangle, Boxes, ChevronRight, Database, FileText, Files, FolderSearch, GitFork, ListChecks, Lock, MessageSquare, Pause, Play, RefreshCcw, Search, X } from "lucide-react";
import type {
  ContextFile,
  DashboardSummary,
  FilePreview,
  GraphMap,
  GraphMapExpansionState,
  GraphIssue,
  GraphNode,
  NodeRelationships,
  OutOfDateLinkScan,
  ProjectContextSummary,
  ProjectScanState,
  ProjectSummary,
  SessionDiscoveryCandidate
} from "../types";
import { aiToolFile } from "../ai-tool-files";
import { api } from "../api";
import { conversationSourceLabel, displayAppText, sessionAppMeta } from "../app-meta";
import { ConceptHelp } from "../BeginnerHelp";
import { graphMapItemCounts } from "../graphMapExpansion";
import { clearFileLinksFilterRequest, pendingFileLinksFilter, ProjectFlowContext, requestFileLinksFilter } from "../projectFlow";
import { displayLocalPath, formatOptionalBytes, formatTimestamp, plainConfidenceLabel, textMentionsDependencyCache } from "../ui";
import { CommentsPanel } from "./CommentsPanel";

const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";
const EmptyConnectorSummary = () => null;
const ProjectAiSummary = connectorFrontendBuild
  ? lazy(() => import("./ProjectAiSummary").then((module) => ({ default: module.ProjectAiSummary })))
  : EmptyConnectorSummary;

export interface ProjectScanAction {
  kind: "scan" | "folders";
  label: string;
  help: string;
  disabled: boolean;
  onSelect: () => void;
}

export interface FileContextMenuTarget {
  nodeId: number;
  projectId?: number | null;
  path: string;
  label: string;
  itemKind?: string;
}

export type FileContextMenuHandler = (target: FileContextMenuTarget, event: MouseEvent<HTMLElement>) => void;
export type SessionContextMenuHandler = (session: SessionDiscoveryCandidate, event: MouseEvent<HTMLElement>) => void;

export const LARGE_LIST_PAGE_SIZE = 40;

export function nextProgressiveListLimit(current: number, total: number, pageSize = LARGE_LIST_PAGE_SIZE) {
  return Math.min(total, Math.max(pageSize, current + pageSize));
}

function ProgressiveListControls({
  shown,
  total,
  noun,
  onMore,
  onAll
}: {
  shown: number;
  total: number;
  noun: string;
  onMore: () => void;
  onAll: () => void;
}) {
  if (shown >= total) return null;
  return (
    <div className="progressive-list-controls" aria-label={`Showing ${shown} of ${total} ${noun}`}>
      <span>Showing {shown} of {total}</span>
      <button type="button" className="secondary-button compact" onClick={onMore} data-help={`Show the next ${LARGE_LIST_PAGE_SIZE} ${noun} in this list.`}>Load more</button>
      <button type="button" className="secondary-button compact" onClick={onAll} data-help={`Show all ${total} ${noun} at once. Very long lists can take a moment.`}>Show all</button>
    </div>
  );
}

export interface ProjectAccountingState {
  label: string;
  tone: "attention" | "ready";
  help: string;
}

export function projectAccountingState(
  hasFootprint: boolean,
  footprintPartial: boolean,
  scanState: ProjectScanState | null
): ProjectAccountingState {
  if (!hasFootprint) {
    return {
      label: "Not counted yet",
      tone: "attention",
      help: "Code Hangar hasn’t added up this project’s size yet. It appears after a scan."
    };
  }
  if (footprintPartial) {
    return {
      label: "Not fully scanned",
      tone: "attention",
      help: "The scan didn’t finish, so the real size may be larger than shown."
    };
  }
  if (scanState && scanState !== "scanned") {
    return {
      label: "May be out of date",
      tone: "attention",
      help: "These sizes come from the last full scan. The project changed since then, so re-scan it to update them."
    };
  }
  return {
    label: "Up to date",
    tone: "ready",
    help: "The last scan finished and these sizes match it."
  };
}

/** Local, no-network "what this project does" card from README + manifests. */
function ProjectSummaryCard({ projectId, connectorBuild }: { projectId: number; connectorBuild: boolean }) {
  const [summary, setSummary] = useState<ProjectContextSummary | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    setSummary(null);
    setError(null);
    void api.projectContextSummary(projectId)
      .then((result) => {
        if (!cancelled) setSummary(result);
      })
      .catch((reason: unknown) => {
        if (!cancelled) setError(reason instanceof Error ? reason.message : String(reason));
      });
    return () => {
      cancelled = true;
    };
  }, [projectId]);
  if (error) {
    return (
      <section className="project-home-section project-summary-card">
        <p className="muted">Couldn’t read this project’s summary: {error}</p>
      </section>
    );
  }
  if (!summary) return null;
  const hasContent =
    summary.kinds.length > 0 ||
    !!summary.readmeTitle ||
    !!summary.readmeExcerpt ||
    summary.runCommands.length > 0;
  if (!hasContent) return null;
  return (
    <section className="project-home-section project-summary-card" data-help="A quick summary read from this project’s README and setup files on this PC. No AI is used and nothing is sent.">
      <h3>{summary.readmeTitle ?? "About this project"}</h3>
      {summary.kinds.length > 0 ? (
        <div className="project-summary-kinds">
          {summary.kinds.map((kind) => (
            <span key={kind} className="chip">{kind}</span>
          ))}
        </div>
      ) : null}
      {summary.readmeExcerpt ? <p className="muted">{summary.readmeExcerpt}</p> : null}
      {summary.runCommands.length > 0 ? (
        <p className="muted">
          <strong>Run:</strong>{" "}
          {summary.runCommands.map((command, index) => (
            <span key={command}>
              {index > 0 ? " · " : ""}
              <code>{command}</code>
            </span>
          ))}
        </p>
      ) : null}
      {connectorBuild ? (
        <Suspense fallback={null}>
          <ProjectAiSummary projectId={projectId} />
        </Suspense>
      ) : null}
    </section>
  );
}

export function ProjectContextHome({
  project,
  files,
  scanState,
  scanAction,
  overlapWarning,
  onOpen,
  onContextMenu,
  onOpenFiles,
  connectorBuild = false
}: {
  project: ProjectSummary | null;
  files: ContextFile[];
  scanState: ProjectScanState | null;
  scanAction: ProjectScanAction | null;
  overlapWarning: string | null;
  /** `docs` is the list as shown, so the reader can offer "2 of 6 · Next". */
  onOpen: (nodeId: number, projectId: number, docs?: ContextFile[]) => void;
  onContextMenu: FileContextMenuHandler;
  onOpenFiles: () => void;
  /** True only in the AI Connector edition; gates the optional AI summary and comments hint. */
  connectorBuild?: boolean;
}) {
  const [showAllContext, setShowAllContext] = useState(false);
  const recommendedFiles = useMemo(() => files.filter((file) => file.recommended), [files]);
  const displayedFiles = showAllContext
    ? files
    : recommendedFiles.length
      ? recommendedFiles.slice(0, 16)
      : files.slice(0, 16);
  const hiddenLoadedCount = Math.max(0, files.length - displayedFiles.length);
  // The total comes from the project list, the docs from their own read. If the
  // list is older than the docs (a scan just finished), never say "4 of 0".
  const docTotal = Math.max(project?.contextCount ?? 0, files.length);
  const showScanAction = Boolean(project && scanAction && scanState !== "scanned");
  if (!project) {
    return (
      <div className="project-home">
        <div className="project-choice-empty">
          <span className="project-choice-eyebrow">Start here</span>
          <h2>Choose a project</h2>
          <p>Pick a project in the sidebar or with Quick open. No projects yet? Press Add projects at the top.</p>
          <div className="project-choice-steps">
            <span><strong>1</strong> Pick a project</span>
            <span><strong>2</strong> See what your AI tools changed</span>
            <span><strong>3</strong> Understand it before changing it</span>
          </div>
        </div>
      </div>
    );
  }
  return (
    <div className="project-home">
      <div className="project-home-intro">
        <span>Project docs</span>
        <div className="heading-with-help">
          <h2>{project.name}</h2>
          <ConceptHelp concept="context" />
        </div>
        <p>Start with the files that explain this project. Every other file is under Files.</p>
      </div>
      {showScanAction && scanAction ? (
        <div className="project-scan-next-step" data-help={scanAction.help}>
          <div>
            <strong>{scanState === "scanning" ? "Scanning now" : "Needs a new scan"}</strong>
            <span>{scanAction.kind !== "scan"
              ? "Code Hangar can’t find the folder this project was added from. Check it in Settings › Project folders."
              : scanState === "scanning"
                ? "You can keep working. The docs and sizes update when the scan finishes."
                : "Its folder changed or hasn’t been fully scanned. Re-scan it so its docs and sizes are up to date."}</span>
          </div>
          <button type="button" onClick={scanAction.onSelect} disabled={scanAction.disabled}>
            {scanAction.kind === "scan" ? <RefreshCcw size={15} /> : <FolderSearch size={15} />}
            {scanAction.label}
          </button>
        </div>
      ) : null}
      <ProjectSummaryCard key={`summary:${project.id}`}projectId={project.id} connectorBuild={connectorBuild} />
      {overlapWarning ? (
        <div className="project-home-warning" data-help="This project’s folder overlaps another project folder. Code Hangar only reads both, but counts and docs may show twice until you remove one from Code Hangar.">
          {overlapWarning}
        </div>
      ) : null}
      <section className="project-home-section">
        <div className="project-home-heading">
          <div>
            <div className="heading-with-help">
              <h3>{showAllContext ? "All project docs" : "Start with these docs"}</h3>
              <ConceptHelp concept="context" />
            </div>
            <p>{recommendedFiles.length || files.length} of {docTotal} project doc{docTotal === 1 ? "" : "s"} recommended. Private and protected docs are listed with their contents hidden.</p>
          </div>
          {files.length > displayedFiles.length || showAllContext ? (
            <button
              type="button"
              className="secondary-button"
              data-help={showAllContext ? "Go back to the short list of recommended docs." : "Show every project doc Code Hangar found, including nested READMEs. Nothing else changes."}
              onClick={() => setShowAllContext((current) => !current)}
            >
              {showAllContext ? "Show recommended" : `Show all (${files.length})`}
            </button>
          ) : null}
        </div>
        {displayedFiles.length ? (
          <div className="project-context-grid">
            {displayedFiles.map((file) => {
              const pathLabel = contextPathLabel(file, project);
              // The tool knowledge base knows what this file actually is — a
              // slash command, a skill, a saved prompt — and the File Details
              // panel already says so. The card was showing contextGroup
              // instead, a coarse bucket that calls everything under .claude/
              // "Agent instructions" and a saved prompt "Additional context",
              // so the same file was described two different ways in one
              // window. Recognising these files is the point of the feature;
              // the card is where it is read first.
              const toolRole = aiToolFile(file.path)?.role;
              return (
                <button type="button" key={`${file.projectId}:${file.nodeId}`} onClick={() => onOpen(file.nodeId, file.projectId, displayedFiles)} onContextMenu={(event) => onContextMenu({ nodeId: file.nodeId, projectId: file.projectId, path: file.path, label: file.displayName, itemKind: "file" }, event)} data-help={`Open ${file.displayName}. ${file.recommendationReason} Right-click for more actions.`}>
                  <FileText size={16} />
                  <span>
                    <strong>{file.displayName}</strong>
                    <small>{toolRole ?? file.contextGroup} · {pathLabel}</small>
                  </span>
                  {file.protectedLevel || file.isSensitive ? <Lock size={13} /> : <ChevronRight size={14} />}
                </button>
              );
            })}
          </div>
        ) : (
          <div className="project-context-empty">
            <FileText size={20} />
            <strong>No project docs found yet</strong>
            <span>{showScanAction ? "Re-scan this project first: its docs list may be out of date. You can still browse its files." : "Code Hangar didn’t find a README, AGENTS.md or other docs in this project. Its other files may still help."}</span>
            <button type="button" className="secondary-button" onClick={onOpenFiles} data-help="Open the full file tree of this project. Opening a file only reads it.">
              <Files size={15} />
              Browse files
            </button>
          </div>
        )}
        {!showAllContext && hiddenLoadedCount > 0 ? (
          <p className="project-home-note" data-help="They’re still here: mostly nested READMEs and other less important docs.">
            {hiddenLoadedCount} more doc{hiddenLoadedCount === 1 ? "" : "s"} not shown. Press Show all to see {hiddenLoadedCount === 1 ? "it" : "them"}.
          </p>
        ) : null}
      </section>
      {/* Sibling keys must differ: with both keyed by project.id, React lost the
          old summary card on every re-render and left its DOM behind (the card
          multiplied on each refresh). */}
      <CommentsPanel key={`comments:${project.id}`} nodeId={project.id} connectorBuild={connectorBuild} showHelp scope="project" />
    </div>
  );
}

function contextPathLabel(file: ContextFile, project: ProjectSummary | null) {
  const normalizedPath = normalizeDisplayPath(file.path);
  const normalizedRoot = project ? normalizeDisplayPath(project.path) : "";
  const lowerPath = normalizedPath.toLocaleLowerCase();
  const lowerRoot = normalizedRoot.toLocaleLowerCase();
  let label = normalizedPath;
  if (normalizedRoot && lowerPath.startsWith(`${lowerRoot}/`)) {
    label = normalizedPath.slice(normalizedRoot.length + 1);
  } else if (normalizedPath.startsWith("fixture://")) {
    label = normalizedPath.replace(/^fixture:\/\/[^/]+\//, "");
  }
  return label === file.displayName ? `./${label}` : label;
}

function normalizeDisplayPath(path: string) {
  return path.replace(/\\/g, "/").replace(/^\/\/\?\/UNC\//, "//").replace(/^\/\/\?\//, "");
}

export function ProjectSpaceHome({
  project,
  footprint,
  scanState,
  scanAction,
  formatOptionalBytes,
  projectStateLabel
}: {
  project: ProjectSummary | null;
  footprint: DashboardSummary["largestProjects"][number] | null;
  scanState: ProjectScanState | null;
  scanAction: ProjectScanAction | null;
  formatOptionalBytes: (value?: number | null) => string;
  projectStateLabel: (state: ProjectScanState) => string;
}) {
  const physicalBytes = footprint?.physicalBytes ?? footprint?.allocatedBytes ?? null;
  const apparentBytes = footprint?.apparentBytes ?? null;
  // The real ratio for the words; only the bar is clamped to its width.
  const physicalShare = physicalBytes != null && apparentBytes != null && apparentBytes > 0
    ? Math.round((physicalBytes / apparentBytes) * 100)
    : 0;
  const physicalBarShare = physicalShare > 0 ? Math.min(100, Math.max(2, physicalShare)) : 0;
  const physicalShareLabel = physicalShare > 100
    ? `${physicalShare - 100}% more than the total file size. Small files each take at least one block on the drive.`
    : physicalShare > 0
      ? `${physicalShare}% of the total file size`
      : "Not counted yet";
  // The folder fact never says "Up to date" next to sizes from a scan that didn't finish.
  const inventoryLabel = footprint?.footprintPartial && scanState === "scanned"
    ? "Scan stopped early"
    : scanState ? projectStateLabel(scanState) : "Not known yet";
  const accounting = projectAccountingState(Boolean(footprint), Boolean(footprint?.footprintPartial), scanState);
  const partialSuffix = footprint?.footprintPartial ? "+" : "";
  const flow = useContext(ProjectFlowContext);
  return (
    <div className="project-home">
      <div className="project-home-intro">
        <span>Disk space</span>
        <div className="heading-with-help">
          <h2>How much space {project?.name ?? "this project"} uses</h2>
          <ConceptHelp concept="space" />
        </div>
        <p>Space on disk is what the files really take up on the drive. Total file size adds up their sizes.</p>
      </div>
      <div className="project-space-card" data-help="Space on disk counts shared copies (hard links) once, so it can differ from the total file size.">
        <div className="project-space-primary">
          <span>Space on disk</span>
          <strong data-help={partialSuffix ? "Not fully scanned. The real size may be larger." : undefined}>{formatOptionalBytes(physicalBytes)}{physicalBytes != null ? partialSuffix : ""}</strong>
          <small>{physicalShareLabel}</small>
        </div>
        <div className="project-space-meter" aria-hidden="true">
          <span style={{ width: `${physicalBarShare}%` }} />
        </div>
        <div className="project-space-facts">
          <span><strong>{formatOptionalBytes(apparentBytes)}{apparentBytes != null ? partialSuffix : ""}</strong><small>Total file size</small></span>
          <span><strong>{inventoryLabel}</strong><small>Folder</small></span>
          {/* "Up to date" twice says nothing new: Sizes shows only when it adds something. */}
          {accounting.label !== inventoryLabel ? (
            <span className={accounting.tone} data-help={accounting.help}><strong>{accounting.label}</strong><small>Sizes</small></span>
          ) : null}
        </div>
        {scanAction && scanState !== "scanned" ? (
          <div className="project-space-actions">
            <button type="button" className="secondary-button compact" disabled={scanAction.disabled} onClick={scanAction.onSelect} data-help={scanAction.help}>
              {scanAction.kind === "scan" ? <RefreshCcw size={15} /> : <FolderSearch size={15} />}
              {scanAction.label}
            </button>
          </div>
        ) : null}
      </div>
      <p className="project-home-note">These numbers only show size. They don’t say what’s safe to delete.</p>
      {flow.openProjectView || flow.startProjectCleanupCheck ? (
        <div className="project-space-next" aria-label="Next steps">
          {flow.openProjectView ? (
            <button
              type="button"
              className="secondary-button"
              onClick={() => {
                requestFileLinksFilter("assets");
                flow.openProjectView?.("connections");
              }}
              data-help="Open File links with the biggest models and caches first. Opening it only reads files."
            >
              <Boxes size={15} /> See biggest items
            </button>
          ) : null}
          {flow.startProjectCleanupCheck ? (
            <button
              type="button"
              className="action-button"
              onClick={() => flow.startProjectCleanupCheck?.()}
              data-help="Open Review & clean and check what removing this project’s files would affect. Checking changes nothing."
            >
              <ListChecks size={15} /> Check what could be cleaned
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

export function ProjectConnectionsHome({
  preview,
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
  onOpen,
  onContextMenu
}: {
  preview: FilePreview | null;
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
  /** Re-scans the project folders the out-of-date notice names. Left out where scanning isn't offered. */
  onRescanOutOfDate?: (scanRootIds: number[]) => void;
  /** Folders being scanned right now: the notice says so instead of offering Re-scan. */
  scanningRootIds?: readonly number[];
  onOpen: (nodeId: number, projectId: number) => void;
  onContextMenu: FileContextMenuHandler;
}) {
  const outOfDateNotice = fileLinksOutOfDateNotice(graphMap?.outOfDateScans, scanningRootIds);
  const outOfDateProjects = outOfDateProjectIds(graphMap?.outOfDateScans);
  // "See biggest items" on Disk space opens this tab on Biggest items.
  const [requestedFilter] = useState<MapFilter | null>(() => pendingFileLinksFilter());
  const [mapFilter, setMapFilter] = useState<MapFilter>(() => requestedFilter ?? "all");
  useEffect(() => clearFileLinksFilterRequest(), []);
  // A requested filter waits for this tab's own load. App reloads the map when the
  // tab opens, and until then the map on screen is empty or left over from an
  // earlier visit (maybe of another project), so its counts can't decide anything.
  const waitingForFreshMap = useRef(requestedFilter !== null);
  const [directNodeLimit, setDirectNodeLimit] = useState(LARGE_LIST_PAGE_SIZE);
  const [cacheNodeLimit, setCacheNodeLimit] = useState(LARGE_LIST_PAGE_SIZE);
  const [issueLimit, setIssueLimit] = useState(LARGE_LIST_PAGE_SIZE);
  const [cacheIssueLimit, setCacheIssueLimit] = useState(LARGE_LIST_PAGE_SIZE);
  const graphNodes = graphMap?.nodes.filter((node) => node.graphKind !== "project") ?? [];
  const workflows = graphNodes.filter((node) => node.graphKind === "workflow");
  const models = graphNodes.filter((node) => node.graphKind.startsWith("model:"));
  const caches = graphNodes.filter((node) => node.graphKind === "cache");
  const groupedAllNodes = groupGraphNodesForDisplay(graphNodes);
  const dependencyCacheNodeIds = new Set(groupedAllNodes.cacheNodes.map((node) => node.nodeId));
  const directWorkflows = workflows.filter((node) => !dependencyCacheNodeIds.has(node.nodeId));
  const cachedWorkflows = workflows.filter((node) => dependencyCacheNodeIds.has(node.nodeId));
  const directModels = models.filter((node) => !dependencyCacheNodeIds.has(node.nodeId));
  const cachedModels = models.filter((node) => dependencyCacheNodeIds.has(node.nodeId));
  const modelUses = graphMap?.edges.filter((edge) => edge.kind === "workflow_references_model").length ?? 0;
  // A model is unreferenced within this bounded local map when no mapped workflow points
  // to it. That is a review signal, not proof that another tool or manual command does not use it.
  const referencedModelIds = new Set(
    (graphMap?.edges ?? [])
      .filter((edge) => edge.kind === "workflow_references_model")
      .map((edge) => edge.targetNodeId),
  );
  const orphanModels = directModels.filter((node) => !referencedModelIds.has(node.nodeId));
  const reclaimableOrphanBytes = orphanModels
    .filter((node) => node.sharedProjectIds.length <= 1 && !node.protectedOrSensitive)
    .reduce((sum, node) => sum + (node.physicalBytes ?? 0), 0);
  // "Assets" (shown as Biggest items) generalizes the orphans view: every model + cache by
  // physical size (largest first), with the SAME reclaimable rule (shared/protected excluded,
  // because another project or tool may still need them). "Risk" (shown as Shared or protected)
  // gathers the assets to check before any cleanup: shared across projects or protected/sensitive
  // (the link issues are shown in their own section below).
  const assetNodes = [...models, ...caches].sort(
    (a, b) => (b.physicalBytes ?? 0) - (a.physicalBytes ?? 0),
  );
  const reclaimableAssetBytes = assetNodes
    .filter((node) => node.sharedProjectIds.length <= 1 && !node.protectedOrSensitive)
    .reduce((sum, node) => sum + (node.physicalBytes ?? 0), 0);
  const riskNodes = graphNodes.filter(
    (node) => node.sharedProjectIds.length > 1 || node.protectedOrSensitive,
  );
  const graphNodeById = new Map(graphNodes.map((node) => [node.nodeId, node]));
  const groupedWorkflows = groupGraphNodesForDisplay(workflows);
  const groupedIssues = groupGraphIssuesForDisplay(graphMap?.issues ?? [], graphNodeById);
  const shownIssues = groupedIssues.issues.slice(0, issueLimit);
  const shownCacheIssues = groupedIssues.cacheIssues.slice(0, cacheIssueLimit);
  const loadedMapItems = graphMap ? graphMapItemCounts(graphMap).loadedItems : 0;
  const totalMapItems = graphMap ? graphMapItemCounts(graphMap).totalItems : 0;
  const mapIsTruncated = loadedMapItems < totalMapItems;
  const mapExpansionPercent = totalMapItems > 0
    ? Math.min(100, Math.round((graphMapExpansion.loadedItems / totalMapItems) * 100))
    : 100;
  const graphCounts = useMemo<GraphOverviewCounts>(
    () => ({
      mapped: totalMapItems,
      workflows: directWorkflows.length,
      cachedWorkflows: cachedWorkflows.length,
      models: directModels.length,
      cachedModels: cachedModels.length,
      caches: groupedAllNodes.cacheNodes.length,
      modelUses,
      unreferenced: orphanModels.length,
      risk: riskNodes.length,
      issues: groupedIssues.issues.length,
      cacheIssues: groupedIssues.cacheIssues.length
    }),
    [
      cachedModels.length,
      cachedWorkflows.length,
      directModels.length,
      directWorkflows.length,
      groupedAllNodes.cacheNodes.length,
      groupedIssues.cacheIssues.length,
      groupedIssues.issues.length,
      modelUses,
      orphanModels.length,
      riskNodes.length,
      totalMapItems,
    ]
  );
  const mapFilters = useMemo(() => graphFiltersForCounts(graphCounts), [graphCounts]);
  const summaryItems = useMemo(() => graphSummaryItems(graphCounts), [graphCounts]);
  useEffect(() => {
    if (graphMapLoading || !graphMap) waitingForFreshMap.current = false;
    const mapReady = !waitingForFreshMap.current && !graphMapLoading && graphMap !== null;
    const next = resolveMapFilter(mapFilter, mapFilters, mapReady);
    if (next !== mapFilter) setMapFilter(next);
  }, [graphMap, graphMapLoading, mapFilter, mapFilters]);
  const visibleGraphNodes = mapFilter === "workflows"
    ? workflows
    : mapFilter === "models"
      ? models
      : mapFilter === "caches"
        ? groupedAllNodes.cacheNodes
        : mapFilter === "assets"
          ? assetNodes
          : mapFilter === "orphans"
            ? orphanModels
            : mapFilter === "risk"
              ? riskNodes
              : mapFilter === "issues"
                ? []
                : graphNodes;
  const { nodes: directGraphNodes, cacheNodes } = groupGraphNodesForDisplay(visibleGraphNodes);
  const shownDirectGraphNodes = directGraphNodes.slice(0, directNodeLimit);
  const shownCacheNodes = cacheNodes.slice(0, cacheNodeLimit);
  const relationshipsReady = preview !== null
    && relationshipsMembership === `${preview.projectId}:${preview.nodeId}`
    && relationships !== null;
  const outgoing = relationshipsReady ? relationships.outgoing : [];
  const incoming = relationshipsReady ? relationships.incoming : [];
  const issues = relationshipsReady ? relationships.issues : [];
  // Links read as last saved (some scan unfinished) are held back and marked even when
  // the map's own list, from an earlier read, says every folder is up to date.
  const linksAsLastSaved = relationshipsReady && relationships.asLastSaved === true;
  const openFileExtraIssues = openFileIssuesMissingFromProjectList(graphMap?.issues ?? [], issues);
  useEffect(() => {
    setDirectNodeLimit(LARGE_LIST_PAGE_SIZE);
    setCacheNodeLimit(LARGE_LIST_PAGE_SIZE);
    setIssueLimit(LARGE_LIST_PAGE_SIZE);
    setCacheIssueLimit(LARGE_LIST_PAGE_SIZE);
  }, [graphMap?.projectId, mapFilter]);
  const mapHelpConcept = mapFilter === "models" || mapFilter === "orphans"
    ? "models"
    : mapFilter === "workflows"
      ? "workflows"
      : mapFilter === "caches"
        ? "caches"
        : "connections";
  return (
    <div className="project-home">
      <div className="project-home-intro">
        <span>File links</span>
        <div className="heading-with-help">
          <h2>How this project’s files link together</h2>
          <ConceptHelp concept="connections" />
        </div>
        <p>See which files link to each other, which models your workflows use and which links are broken. Nothing is sent anywhere.</p>
      </div>
      {!preview ? (
        <p className="project-home-note file-links-open-hint">Open a file (from Files, or from the lists below) to see what it links to and what links to it.</p>
      ) : null}
      <div className="connection-summary">
        {summaryItems.map((item) => (
          <span key={item.key}>
            <strong>{item.count}</strong> {item.label}
            {item.key === "mapped" && mapIsTruncated ? <small>Showing {loadedMapItems} so far</small> : null}
            {item.key === "workflows" && cachedWorkflows.length ? <small>{cachedWorkflows.length} more inside caches</small> : null}
            {item.key === "models" && cachedModels.length ? <small>{cachedModels.length} more inside caches</small> : null}
          </span>
        ))}
      </div>
      {outOfDateNotice ? (
        <div className="project-home-warning graph-map-warning file-links-out-of-date" role="status" data-help="Links are worked out across all your project folders, since a file in one project can be linked from another, so a folder that isn’t up to date can affect this project’s links too. The links shown are the ones Code Hangar saved last.">
          <AlertTriangle size={15} aria-hidden="true" />
          <span>
            {outOfDateNotice.text}
            <ul className="file-links-out-of-date-list">
              {outOfDateNotice.folders.slice(0, FILE_LINKS_NOTICE_FOLDERS_SHOWN).map((folder) => (
                <li key={folder.scanRootId}><strong>{folder.name}</strong>: {folder.why}</li>
              ))}
              {outOfDateNotice.folders.length > FILE_LINKS_NOTICE_FOLDERS_SHOWN ? (
                <li>and {outOfDateNotice.folders.length - FILE_LINKS_NOTICE_FOLDERS_SHOWN} more.</li>
              ) : null}
            </ul>
          </span>
          {onRescanOutOfDate && outOfDateNotice.buttonLabel ? (
            <button type="button" className="secondary-button compact" onClick={() => onRescanOutOfDate(outOfDateNotice.scanRootIds)} data-help="Scan again the folders a re-scan can bring up to date. Scanning only reads your files.">
              <RefreshCcw size={14} aria-hidden="true" />{outOfDateNotice.buttonLabel}
            </button>
          ) : null}
        </div>
      ) : null}
      {graphMap?.partial && !outOfDateProjects.has(graphMap.projectId) ? <div className="project-home-warning graph-map-warning" data-help="A scan of this project didn’t finish, so some workflows or models may be missing from File links."><AlertTriangle size={15} />This project wasn’t fully scanned, so some links may be missing. Re-scan it before relying on these totals.</div> : null}
      {graphMap && (mapIsTruncated || graphMapExpansion.status !== "idle") ? (
        <section className={`graph-map-expansion ${graphMapExpansion.status === "error" ? "error" : ""}`} aria-live="polite">
          <div className="graph-map-expansion-copy">
            <AlertTriangle size={16} aria-hidden="true" />
            <span>
              <strong>{graphMapExpansion.status === "complete" ? "All items loaded" : `${loadedMapItems} of ${totalMapItems} items loaded`}</strong>
              <small>{graphMapExpansion.message ?? "The first load has a size limit. Load the rest in batches when you need everything."}</small>
            </span>
          </div>
          <div className="graph-map-expansion-progress" aria-label={`${mapExpansionPercent}% of all file links loaded`}>
            <span style={{ width: `${mapExpansionPercent}%` }} />
          </div>
          <div className="graph-map-expansion-actions">
            {graphMapExpansion.status === "loading" || graphMapExpansion.status === "pausing" ? (
              <button type="button" className="secondary-button compact" disabled={graphMapExpansion.status === "pausing"} onClick={onPauseGraphMap} data-help="Pause after the current batch. Everything already loaded stays.">
                <Pause size={14} aria-hidden="true" />{graphMapExpansion.status === "pausing" ? "Pausing…" : "Pause"}
              </button>
            ) : graphMapExpansion.status === "paused" ? (
              <button type="button" className="secondary-button compact" onClick={onContinueGraphMap} data-help="Keep loading from where it paused. It doesn’t start over.">
                <Play size={14} aria-hidden="true" />Continue
              </button>
            ) : mapIsTruncated ? (
              <button type="button" className="secondary-button compact" onClick={onExpandGraphMap} data-help="Load the remaining items in batches. Code Hangar asks you first, because a big project can take a while and use more memory.">
                <Play size={14} aria-hidden="true" />{graphMapExpansion.status === "error" ? "Try loading again" : "Load all items"}
              </button>
            ) : null}
          </div>
        </section>
      ) : null}
      <div className="graph-map-filters" role="tablist" aria-label="Show in File links">
        {mapFilters.map((filter) => (
          <button
            key={filter}
            type="button"
            className={`segmented ${mapFilter === filter ? "active" : ""}`}
            onClick={() => setMapFilter(filter)}
            role="tab"
            aria-selected={mapFilter === filter}
            data-help={graphFilterHelp(filter)}
          >
            {graphFilterLabel(filter)}
          </button>
        ))}
      </div>
      {graphMapLoading ? (
        <section className="project-home-section" aria-busy="true">
          <div className="connection-group-head">
            <h3>Finding links between files</h3>
          </div>
          <div className="connection-list connection-list-skeleton" aria-hidden="true">
            <span className="skeleton connection-skeleton-row" />
            <span className="skeleton connection-skeleton-row" />
            <span className="skeleton connection-skeleton-row" />
          </div>
        </section>
      ) : null}
      {graphMapError ? <div className="graph-map-error" role="alert">Couldn’t load File links: {graphMapError}</div> : null}
      {!graphMapLoading && !graphMapError && graphMap && mapFilter !== "issues" ? (
        <section className="project-home-section">
          <div className="connection-group-head">
            <div className="heading-with-help"><h3>{graphFilterLabel(mapFilter)}</h3><ConceptHelp concept={mapHelpConcept} /></div>
            {visibleGraphNodes.length ? <span className="relationship-count-pill">{visibleGraphNodes.length}</span> : null}
          </div>
          {mapFilter === "orphans" && orphanModels.length && outOfDateNotice ? (
            // A link saved before a folder changed can't say a model is unused, so no total here.
            <p className="project-home-note file-links-orphans-out-of-date" data-help="No workflow Code Hangar found points to these models. That’s a hint, not proof: another tool may still use them, and some links here may be out of date.">
              No workflow points to these models, as far as Code Hangar can tell, but some links here may be out of date. Re-scan first to see how much space could be freed.
            </p>
          ) : mapFilter === "orphans" && orphanModels.length ? (
            <p className="project-home-note" data-help="No workflow Code Hangar found points to these models. That’s a hint, not proof: another tool may still use them. Shared or protected models aren’t counted in the total.">
              No workflow points to these models, as far as Code Hangar can tell. Up to <strong>{formatOptionalBytes(reclaimableOrphanBytes)}</strong> could be freed after you check them. Shared and protected models aren’t counted.
            </p>
          ) : null}
          {mapFilter === "assets" && assetNodes.length && outOfDateNotice ? (
            // Which project shares a file comes from scans that aren't all up to date, so no total here.
            <p className="project-home-note file-links-assets-out-of-date" data-help="Every model and cache, largest first. Which items are shared comes from the scans, and some aren’t up to date.">
              Largest first. Some project folders aren’t up to date, so Code Hangar can’t tell yet which of these are shared. Re-scan first to see how much space could be freed.
            </p>
          ) : mapFilter === "assets" && assetNodes.length ? (
            <p className="project-home-note" data-help="Every model and cache, largest first. The total leaves out shared and protected items, because another project or tool may still need them.">
              Largest first. Up to <strong>{formatOptionalBytes(reclaimableAssetBytes)}</strong> could be freed after you check them. Shared and protected items aren’t counted in that total.
            </p>
          ) : null}
          {mapFilter === "risk" && riskNodes.length ? (
            <p className="project-home-note" data-help="Items shared with other projects, or protected. Check them before cleaning anything up. Links and files to check are listed below.">
              Shared or protected. Check these before cleaning up: they’re never counted as space you could free. Links and files to check are listed below.
            </p>
          ) : null}
          {visibleGraphNodes.length ? (
            <div className="connection-list graph-node-list">
              {shownDirectGraphNodes.map((node) => (
                <button type="button" key={`${node.projectId}:${node.nodeId}-${node.graphKind}`} onClick={() => onOpen(node.nodeId, node.projectId)} onContextMenu={(event) => onContextMenu({ nodeId: node.nodeId, projectId: node.projectId, path: node.path, label: node.displayName, itemKind: node.itemKind }, event)} data-help={`${graphNodeHelp(node)} Right-click for more actions.`}>
                  {graphNodeIcon(node)}
                  <span><strong>{node.displayName}</strong><small>{displayLocalPath(node.path)}</small></span>
                  <small>{withOutOfDateMark(graphNodeSummary(node), outOfDateProjects.has(node.projectId))}</small>
                </button>
              ))}
              <ProgressiveListControls
                shown={shownDirectGraphNodes.length}
                total={directGraphNodes.length}
                noun="items"
                onMore={() => setDirectNodeLimit((current) => nextProgressiveListLimit(current, directGraphNodes.length))}
                onAll={() => setDirectNodeLimit(directGraphNodes.length)}
              />
              {cacheNodes.length ? (
                <details className="graph-cache-group">
                  <summary data-help="Show items inside package and tool caches, kept apart from the project’s own files.">Inside caches ({cacheNodes.length})</summary>
                  <div className="connection-list">
                    {shownCacheNodes.map((node) => (
                      <button type="button" key={`${node.projectId}:${node.nodeId}-${node.graphKind}`} onClick={() => onOpen(node.nodeId, node.projectId)} onContextMenu={(event) => onContextMenu({ nodeId: node.nodeId, projectId: node.projectId, path: node.path, label: node.displayName, itemKind: node.itemKind }, event)} data-help={`${graphNodeHelp(node)} Right-click for more actions.`}>
                        {graphNodeIcon(node)}
                        <span><strong>{node.displayName}</strong><small>{displayLocalPath(node.path)}</small></span>
                        <small>{withOutOfDateMark(graphNodeSummary(node), outOfDateProjects.has(node.projectId))}</small>
                      </button>
                    ))}
                  </div>
                  <ProgressiveListControls
                    shown={shownCacheNodes.length}
                    total={cacheNodes.length}
                    noun="cache items"
                    onMore={() => setCacheNodeLimit((current) => nextProgressiveListLimit(current, cacheNodes.length))}
                    onAll={() => setCacheNodeLimit(cacheNodes.length)}
                  />
                </details>
              ) : null}
            </div>
          ) : <p className="muted result-empty">{graphEmptyMessage(mapFilter)}</p>}
          {cacheNodes.length ? <p className="muted result-empty">{cacheNodes.length} of {visibleGraphNodes.length} items are inside caches. They’re grouped only to keep the list readable.</p> : null}
        </section>
      ) : null}
      {!graphMapLoading && graphMap && (mapFilter === "all" || mapFilter === "issues" || mapFilter === "risk") ? (
        <section className="project-home-section">
          <div className="connection-group-head">
            <div className="heading-with-help"><h3>Links and files to check</h3><ConceptHelp concept="references" /></div>
            {groupedIssues.issues.length ? <span className="relationship-count-pill warn">{groupedIssues.issues.length} in this project</span> : null}
          </div>
          {graphMap.issues.length ? (
            <p className="project-home-note">Broken or unclear links, possible duplicate models and caches other projects may share. Each row says which it is.</p>
          ) : null}
          {graphMap.issues.length ? (
            <div className="connection-list graph-issue-list">
              {shownIssues.map((issue, index) => (
                <button type="button" key={`${issue.projectId ?? graphMap.projectId}:${issue.nodeId}-${issue.kind}-${issue.target}-${index}`} onClick={() => onOpen(issue.nodeId, issue.projectId ?? graphMap.projectId)} onContextMenu={(event) => {
                  const node = graphNodeById.get(issue.nodeId);
                  onContextMenu({ nodeId: issue.nodeId, projectId: issue.projectId ?? node?.projectId, path: graphIssueContextPath(issue, node), label: node?.displayName ?? issue.target, itemKind: node?.itemKind ?? "file" }, event);
                }} data-help={`${graphIssueActionHelp(issue.kind, issue.target)} ${graphIssueHelp(issue.kind)} Right-click for more actions.`}>
                  <AlertTriangle size={15} />
                  <span><strong>{graphIssueLabel(issue.kind)}</strong><small>{issue.target}</small></span>
                  <small>{withOutOfDateMark(plainConfidenceLabel(issue.confidence, "signal"), outOfDateProjects.has(issue.projectId ?? graphMap.projectId))}</small>
                </button>
              ))}
              <ProgressiveListControls
                shown={shownIssues.length}
                total={groupedIssues.issues.length}
                noun="items to check"
                onMore={() => setIssueLimit((current) => nextProgressiveListLimit(current, groupedIssues.issues.length))}
                onAll={() => setIssueLimit(groupedIssues.issues.length)}
              />
              {groupedIssues.cacheIssues.length ? (
                <details className="graph-cache-group">
                  <summary data-help="Show the links and files to check found inside package and tool caches, kept apart from the project’s own files.">To check in caches ({groupedIssues.cacheIssues.length})</summary>
                  <div className="connection-list">
                    {shownCacheIssues.map((issue, index) => (
                      <button type="button" key={`${issue.projectId ?? graphMap.projectId}:${issue.nodeId}-${issue.kind}-${issue.target}-cache-${index}`} onClick={() => onOpen(issue.nodeId, issue.projectId ?? graphMap.projectId)} onContextMenu={(event) => {
                        const node = graphNodeById.get(issue.nodeId);
                        onContextMenu({ nodeId: issue.nodeId, projectId: issue.projectId ?? node?.projectId, path: graphIssueContextPath(issue, node), label: node?.displayName ?? issue.target, itemKind: node?.itemKind ?? "file" }, event);
                      }} data-help={`${graphIssueActionHelp(issue.kind, issue.target)} ${graphIssueHelp(issue.kind)} Right-click for more actions.`}>
                        <AlertTriangle size={15} />
                        <span><strong>{graphIssueLabel(issue.kind)}</strong><small>{issue.target}</small></span>
                        <small>{withOutOfDateMark(plainConfidenceLabel(issue.confidence, "signal"), outOfDateProjects.has(issue.projectId ?? graphMap.projectId))}</small>
                      </button>
                    ))}
                  </div>
                  <ProgressiveListControls
                    shown={shownCacheIssues.length}
                    total={groupedIssues.cacheIssues.length}
                    noun="cache items to check"
                    onMore={() => setCacheIssueLimit((current) => nextProgressiveListLimit(current, groupedIssues.cacheIssues.length))}
                    onAll={() => setCacheIssueLimit(groupedIssues.cacheIssues.length)}
                  />
                </details>
              ) : null}
            </div>
          ) : openFileExtraIssues.length ? null : <p className="plan-clean-note"><span className="plan-clean-check" aria-hidden="true">✓</span>{PROJECT_LINKS_CLEAN_NOTE}</p>}
          {preview && openFileExtraIssues.length ? (
            <p className="project-home-note" data-help="This list is built from workflows, models and caches. Links inside documents are checked file by file, so the open file’s own broken links are listed in its section below.">
              <AlertTriangle size={13} aria-hidden="true" /> {openFileIssuesPointer(preview.displayName, openFileExtraIssues.length)}
            </p>
          ) : null}
          {groupedIssues.cacheIssues.length ? <p className="muted result-empty">{groupedIssues.cacheIssues.length} of the {graphMap.issues.length} items to check come from caches. They’re grouped only to keep the list readable.</p> : null}
        </section>
      ) : null}
      {preview ? <section className="project-home-section file-connections-section">
        <div className="connection-group-head">
          <div className="heading-with-help"><h3>Links in the open file</h3><ConceptHelp concept="linksInOpenFile" /></div>
          {[...outgoing, ...incoming].length ? <span className="relationship-count-pill">{outgoing.length + incoming.length}</span> : null}
        </div>
        {/* A file's own issues are only the saved link problems (a link to nothing, a name that matches several files, a workflow that couldn't be read); possible duplicates and shared caches exist only in the project-wide list above. */}
        {/* While the links load the line says "Checking links…": "links to 0 · 0 broken" read as a real result. */}
        <p className="project-home-note">{relationshipsReady
          ? <><strong>{preview.displayName}</strong> · links to {outgoing.length} · linked from {incoming.length} · {issues.length} broken or unclear</>
          : <><strong>{preview.displayName}</strong> · Checking links…</>}</p>
      {relationshipsLoading ? (
        <div className="connection-list connection-list-skeleton" aria-hidden="true" data-help="Links load after the file opens, so the file shows first.">
          <span className="skeleton connection-skeleton-row" />
          <span className="skeleton connection-skeleton-row" />
        </div>
      ) : null}
        {[...outgoing, ...incoming].length ? (
          <div className="connection-list">
            {[...outgoing, ...incoming].map((relationship, index) => (
              <button type="button" key={`${relationship.projectId}:${relationship.nodeId}-${relationship.path}-${index}`} onClick={() => onOpen(relationship.nodeId, relationship.projectId)} onContextMenu={(event) => onContextMenu({ nodeId: relationship.nodeId, projectId: relationship.projectId, path: relationship.path, label: relationship.displayName, itemKind: relationship.itemKind }, event)} data-help={`Open the linked file ${relationship.displayName}. Right-click for more actions.`}>
                <FileText size={15} />
                <span><strong>{relationship.displayName}</strong><small>{displayLocalPath(relationship.path)}</small></span>
                <small>{withOutOfDateMark(plainConfidenceLabel(relationship.confidence, "link"), linksAsLastSaved || outOfDateProjects.has(relationship.projectId) || outOfDateProjects.has(preview.projectId))}</small>
              </button>
            ))}
          </div>
        ) : !relationshipsLoading && relationshipsReady && (outOfDateNotice || linksAsLastSaved) ? (
          // Links as last saved may never have been worked out for this file: no check mark.
          <p className="project-home-note file-links-none-saved">{FILE_LINKS_NONE_SAVED}</p>
        ) : !relationshipsLoading && relationshipsReady ? <p className="plan-clean-note"><span className="plan-clean-check" aria-hidden="true">✓</span>No links found for this file.</p> : null}
        {/*
          The note above has always counted these, and nothing ever drew them:
          the app said "1 need review" about the open file and gave no way to
          find out which link it meant. The project-wide list further up is a
          different set — it does not include a broken link in the file you are
          reading. These rows are text, not buttons, on purpose: the whole point
          of an unresolved link is that there is nothing on the other side to
          open.
        */}
        {issues.map((issue, index) => (
          <p className="project-home-note" key={`${issue.projectId}:${issue.nodeId}-${issue.kind}-${issue.target}-${index}`} data-help={graphIssueHelp(issue.kind)}>
            <AlertTriangle size={13} aria-hidden="true" /> <strong>{graphIssueLabel(issue.kind)}:</strong> {issue.evidence ? `${issue.target} (${issue.evidence})` : issue.target}
          </p>
        ))}
      </section> : null}
      {/* end of the open file's links (the hint for when no file is open sits near the top) */}
    </div>
  );
}

export type MapFilter = "all" | "workflows" | "models" | "caches" | "assets" | "orphans" | "risk" | "issues";

export interface GraphOverviewCounts {
  mapped: number;
  workflows: number;
  cachedWorkflows: number;
  models: number;
  cachedModels: number;
  caches: number;
  modelUses: number;
  unreferenced: number;
  risk: number;
  issues: number;
  cacheIssues: number;
}

export interface GraphSummaryItem {
  key: "mapped" | "workflows" | "models" | "caches" | "modelUses" | "unreferenced" | "issues" | "cacheIssues";
  count: number;
  label: string;
}

function countedLabel(count: number, singular: string, plural = `${singular}s`) {
  return count === 1 ? singular : plural;
}

export function graphSummaryItems(counts: GraphOverviewCounts): GraphSummaryItem[] {
  const items: GraphSummaryItem[] = [
    { key: "mapped", count: counts.mapped, label: countedLabel(counts.mapped, "item") }
  ];
  if (counts.workflows > 0) items.push({ key: "workflows", count: counts.workflows, label: countedLabel(counts.workflows, "workflow") });
  if (counts.models > 0) items.push({ key: "models", count: counts.models, label: countedLabel(counts.models, "model") });
  if (counts.caches > 0) items.push({ key: "caches", count: counts.caches, label: "inside caches" });
  if (counts.modelUses > 0) items.push({ key: "modelUses", count: counts.modelUses, label: countedLabel(counts.modelUses, "workflow-to-model link") });
  if (counts.unreferenced > 0) items.push({ key: "unreferenced", count: counts.unreferenced, label: countedLabel(counts.unreferenced, "model with no known links", "models with no known links") });
  // "issues" holds broken or unclear links, but also possible duplicate models and
  // caches other projects may share, so the count names neither as damage.
  items.push({ key: "issues", count: counts.issues, label: countedLabel(counts.issues, "thing to check", "things to check") });
  if (counts.cacheIssues > 0) items.push({ key: "cacheIssues", count: counts.cacheIssues, label: "to check in caches" });
  return items;
}

/**
 * The filter File links shows. A filter the map has nothing for falls back to All
 * items, but only once a map has loaded: while it loads every count is 0, and
 * falling back then would drop the filter another tab asked for ("See biggest items").
 */
export function resolveMapFilter(current: MapFilter, available: MapFilter[], mapReady: boolean): MapFilter {
  if (!mapReady || available.includes(current)) return current;
  return "all";
}

export function graphFiltersForCounts(counts: GraphOverviewCounts): MapFilter[] {
  const filters: MapFilter[] = ["all"];
  if (counts.workflows + counts.cachedWorkflows > 0) filters.push("workflows");
  if (counts.models + counts.cachedModels > 0) filters.push("models");
  if (counts.caches > 0) filters.push("caches");
  if (counts.models + counts.cachedModels + counts.caches > 0) filters.push("assets");
  if (counts.unreferenced > 0) filters.push("orphans");
  if (counts.risk > 0) filters.push("risk");
  if (counts.issues + counts.cacheIssues > 0) filters.push("issues");
  return filters;
}

export function groupGraphNodesForDisplay(nodes: GraphNode[]): { nodes: GraphNode[]; cacheNodes: GraphNode[] } {
  const cacheNodes: GraphNode[] = [];
  const directNodes: GraphNode[] = [];
  for (const node of nodes) {
    const nodeText = [node.path, node.displayName, ...node.details].join(" ");
    if (textMentionsDependencyCache(nodeText)) cacheNodes.push(node);
    else directNodes.push(node);
  }
  if (!cacheNodes.length) return { nodes, cacheNodes };
  return { nodes: directNodes, cacheNodes };
}

export function groupGraphIssuesForDisplay(issues: GraphIssue[], nodeById: Map<number, GraphNode>): { issues: GraphIssue[]; cacheIssues: GraphIssue[] } {
  const cacheIssues: GraphIssue[] = [];
  const directIssues: GraphIssue[] = [];
  for (const issue of issues) {
    const node = nodeById.get(issue.nodeId);
    const issueText = [
      issue.sourcePath,
      node?.path,
      node?.displayName,
      ...(node?.details ?? []),
      issue.target,
      issue.evidence ?? ""
    ].filter(Boolean).join(" ");
    if (textMentionsDependencyCache(issueText)) cacheIssues.push(issue);
    else directIssues.push(issue);
  }
  if (!cacheIssues.length) return { issues, cacheIssues };
  return { issues: directIssues, cacheIssues };
}

export function graphIssueContextPath(issue: GraphIssue, node?: GraphNode): string {
  return node?.path ?? issue.sourcePath ?? issue.target;
}

export function graphFilterLabel(filter: MapFilter) {
  if (filter === "all") return "All items";
  if (filter === "workflows") return "Workflows";
  if (filter === "models") return "Models";
  if (filter === "caches") return "Caches";
  if (filter === "assets") return "Biggest items";
  if (filter === "orphans") return "Models with no known links";
  if (filter === "risk") return "Shared or protected";
  return "Links and files to check";
}

function graphFilterHelp(filter: MapFilter) {
  if (filter === "workflows") return "Show workflow files (JSON) and the models they name.";
  if (filter === "models") return "Show model files such as checkpoints, LoRAs, VAEs, GGUF and ONNX files.";
  if (filter === "caches") return "Show models, workflows and folders inside package and tool caches. Being listed here isn’t advice to delete them.";
  if (filter === "assets") return "Show every model and cache by space on disk, largest first. Shared and protected items aren’t counted in the space you could free.";
  if (filter === "orphans") return "Show model files that no workflow links to. That’s a hint, not proof. Shared or protected models aren’t counted as space you could free.";
  if (filter === "risk") return "Show items shared with other projects, or protected, plus the links and files to check. Check these before cleaning up.";
  if (filter === "issues") return "Show links that point at nothing, match several files or couldn’t be read, plus possible duplicate models and caches other projects may share.";
  return "Show every workflow, model and cache Code Hangar found in this project.";
}

function graphEmptyMessage(filter: MapFilter) {
  if (filter === "all") return "No workflows, models or caches found in this project.";
  if (filter === "workflows") return "No workflow files found in this project.";
  if (filter === "models") return "No model files found in this project.";
  if (filter === "caches") return "Nothing found inside package or tool caches.";
  if (filter === "assets") return "No models or caches found in this project.";
  if (filter === "orphans") return "Every model found is linked from at least one workflow.";
  if (filter === "risk") return "Nothing shared or protected found. Any links or files to check are listed below.";
  return PROJECT_LINKS_CLEAN_NOTE;
}

/**
 * The project-wide "Links and files to check" list is built from workflows, models
 * and caches. A broken link inside a document (README.md pointing at nope.md) is
 * found file by file and shown under "Links in the open file", so this list can't
 * promise "no broken links" on its own: that read as a contradiction right next to
 * an open file with "1 broken or unclear".
 */
export const PROJECT_LINKS_CLEAN_NOTE = "No broken workflow or model links, possible duplicate models or shared caches found. Links inside documents are checked file by file: open a file to see its own.";

type IssueKey = Pick<GraphIssue, "nodeId" | "kind" | "target">;

function sameGraphIssue(a: IssueKey, b: IssueKey) {
  return a.nodeId === b.nodeId && a.kind === b.kind && a.target === b.target;
}

/** The open file's broken or unclear links that the project-wide list doesn't already show. */
export function openFileIssuesMissingFromProjectList<T extends IssueKey>(projectIssues: IssueKey[], openFileIssues: T[]): T[] {
  return openFileIssues.filter((issue) => !projectIssues.some((listed) => sameGraphIssue(listed, issue)));
}

/** One sentence that points from the project-wide list to the open file's own link problems. */
export function openFileIssuesPointer(displayName: string, count: number) {
  if (count <= 0) return null;
  return `${displayName} has ${count} broken or unclear ${count === 1 ? "link" : "links"} that ${count === 1 ? "isn’t" : "aren’t"} in this list. See Links in the open file below.`;
}

/** "Links in the open file" when it has none saved while some folders aren’t up to date. */
export const FILE_LINKS_NONE_SAVED = "No saved links for this file. Some links here may be out of date.";

/** What a row says after its own details when its project folder isn’t up to date. */
export const FILE_LINKS_ROW_OUT_OF_DATE = "may be out of date";

export interface FileLinksOutOfDateFolder {
  scanRootId: number;
  name: string;
  /** Why this folder isn’t up to date, and what helps when a re-scan doesn’t. */
  why: string;
}

export interface FileLinksOutOfDateNotice {
  text: string;
  /** Every folder the notice counts, each once, with its own reason. */
  folders: FileLinksOutOfDateFolder[];
  /** Null when no folder in the list can be brought up to date by scanning it again. */
  buttonLabel: string | null;
  /** The project folders the button re-scans: only those a re-scan helps, not being scanned now. */
  scanRootIds: number[];
}

/** How many folders the notice names before "and N more". */
export const FILE_LINKS_NOTICE_FOLDERS_SHOWN = 5;

const READ_THE_SAME_WAY = "Scanning again reads it the same way, so links from that part stay unknown.";
/**
 * A file Windows didn’t let Code Hangar read, or that changed while being read. The same
 * recorded text covers a file another program held open (a re-scan may read it) and one
 * whose permissions keep Code Hangar out (a re-scan reads it the same way), so the tail
 * names both.
 */
const MAY_READ_ON_RESCAN =
  "If another program had it open or it was still changing, scanning again may read it. If its permissions don’t let Code Hangar open it, it stays unread.";

function outOfDateFolderWhy(scan: OutOfDateLinkScan, scanning: boolean) {
  if (scanning) return "being scanned now.";
  switch (scan.reason) {
    case "changed":
      return "changed since its last scan.";
    case "not_fully_scanned":
      return "its last scan didn’t finish.";
    case "part_unreadable":
      // The backend's one plain sentence (never a private name, never raw scanner text).
      return `${scan.detail ?? "Code Hangar couldn’t read part of it."} ${scan.rescanHelps ? MAY_READ_ON_RESCAN : READ_THE_SAME_WAY}`;
    case "missing":
      return "folder not found. Scanning again won’t help: check whether it was moved, or remove it in Settings › Project folders.";
    case "unreachable":
      return "Code Hangar can’t open this folder right now. Check that its drive is connected and that you can open it, then re-scan it.";
  }
}

/**
 * The notice at the top of File links when some project folders aren’t up to date.
 * The page used to refuse every link then; it now shows the links as last saved,
 * names each folder with its reason, and offers Re-scan only for the folders a
 * re-scan can bring up to date (never for one being scanned now).
 */
export function fileLinksOutOfDateNotice(
  scans: OutOfDateLinkScan[] | undefined,
  scanningRootIds: readonly number[] = []
): FileLinksOutOfDateNotice | null {
  if (!scans?.length) return null;
  const scanning = new Set(scanningRootIds);
  const byRoot = new Map<number, OutOfDateLinkScan>();
  for (const scan of scans) {
    if (!byRoot.has(scan.scanRootId)) byRoot.set(scan.scanRootId, scan);
  }
  const unique = [...byRoot.values()];
  const count = unique.length;
  const folders = unique.map((scan) => ({
    scanRootId: scan.scanRootId,
    name: scan.name,
    why: outOfDateFolderWhy(scan, scanning.has(scan.scanRootId))
  }));
  const rescannable = unique.filter((scan) => scan.rescanHelps && !scanning.has(scan.scanRootId));
  const buttonLabel = rescannable.length === 0
    ? null
    : rescannable.length === 1 ? `Re-scan ${rescannable[0].name}` : `Re-scan ${rescannable.length} folders`;
  return {
    text: `${count === 1 ? "1 project folder isn’t" : `${count} project folders aren’t`} up to date, so some links here may be out of date.`,
    folders,
    buttonLabel,
    scanRootIds: rescannable.map((scan) => scan.scanRootId)
  };
}

/** The projects whose folder isn’t up to date, so their rows can say so. */
export function outOfDateProjectIds(scans: OutOfDateLinkScan[] | undefined): Set<number> {
  return new Set((scans ?? []).flatMap((scan) => scan.projectId === null ? [] : [scan.projectId]));
}

function withOutOfDateMark(text: string, outOfDate: boolean) {
  return outOfDate ? `${text} · ${FILE_LINKS_ROW_OUT_OF_DATE}` : text;
}

// Model words that are written in capitals, or in mixed case for LoRA. A detail
// such as "lora" or "sdxl" reads as LoRA or SDXL wherever it shows, and no other
// word's case changes.
const GRAPH_ACRONYMS: Record<string, string> = { lora: "LoRA", vae: "VAE", gguf: "GGUF", onnx: "ONNX", sdxl: "SDXL" };
const GRAPH_ACRONYM_PATTERN = /(?<![A-Za-z0-9])(lora|vae|gguf|onnx|sdxl)(s?)(?![A-Za-z0-9])/gi;

export function graphDetailText(text: string) {
  return text.replace(GRAPH_ACRONYM_PATTERN, (_match, word: string, plural: string) => `${GRAPH_ACRONYMS[word.toLowerCase()]}${plural.toLowerCase()}`);
}

/** Capitalises only the first letter, so names and ids in the rest stay as written. */
function capitaliseFirst(text: string) {
  return text ? `${text.charAt(0).toUpperCase()}${text.slice(1)}` : text;
}

function graphNodeKindLabel(node: Pick<GraphNode, "graphKind">) {
  if (node.graphKind === "workflow") return "Workflow";
  if (node.graphKind === "cache") return "Cache";
  if (node.graphKind.startsWith("model:")) return capitaliseFirst(graphDetailText(node.graphKind.slice("model:".length).replaceAll("_", " ")));
  return "File";
}

function graphNodeHelp(node: GraphNode) {
  const shared = node.sharedProjectIds.length > 1
    ? ` It’s in ${node.sharedProjectIds.length} of your projects, so it’s shared.`
    : "";
  const header = node.details.length ? ` Details from the file: ${node.details.join("; ")}.` : "";
  if (node.graphKind === "workflow") return `Open workflow ${node.displayName}. Code Hangar only read the parts of this file that name models.${shared}`;
  if (node.graphKind === "cache") {
    const cacheDetails = node.details.length ? ` Kind of cache: ${node.details.join("; ")}.` : "";
    return `Open cache folder ${node.displayName}. A cache may be shared, so it isn’t automatically safe to remove.${cacheDetails}${shared}`;
  }
  return `Open model file ${node.displayName}. Its type is worked out from its name and folder.${header}${shared}`;
}

function graphNodeIcon(node: GraphNode) {
  if (node.graphKind === "workflow") return <GitFork size={15} />;
  if (node.graphKind === "cache") return <Database size={15} />;
  return <Boxes size={15} />;
}

export function graphNodeSummary(node: Pick<GraphNode, "graphKind" | "details" | "physicalBytes" | "sharedProjectIds">) {
  const parts = [graphNodeKindLabel(node)];
  if (node.details.length) parts.push(node.details.map(graphDetailText).join(" · "));
  if (node.physicalBytes != null) parts.push(formatOptionalBytes(node.physicalBytes));
  if (node.sharedProjectIds.length > 1) parts.push(`shared by ${node.sharedProjectIds.length} projects`);
  return parts.join(" · ");
}

/** Plain name for a link problem. The Details pane uses the same names. */
export function graphIssueLabel(kind: string) {
  // Markdown links are what most of this app's users will hit first, and they
  // used to land on the generic fallback below — "Reference needs review" says
  // nothing about whether the file is absent or the name matches two of them.
  if (kind === "unresolved_markdown_link") return "Link points at a file that is not there";
  if (kind === "ambiguous_markdown_link") return "Link matches more than one file";
  if (kind === "missing_model_reference") return "Model not found";
  if (kind === "ambiguous_model_reference") return "Model name matches several files";
  if (kind === "duplicate_model_candidate") return "Possible duplicate model";
  if (kind === "shared_cache_candidate") return "Cache may be shared";
  if (kind === "workflow_parse_error") return "Workflow file couldn’t be read";
  return "Link to check";
}

function graphIssueActionHelp(kind: string, target: string) {
  if (kind === "shared_cache_candidate") return `Open cache folder ${target}.`;
  if (kind === "duplicate_model_candidate") return `Open model ${target}.`;
  if (kind === "unresolved_markdown_link" || kind === "ambiguous_markdown_link") return `Open the file that links to ${target}.`;
  return `Open the workflow that names ${target}.`;
}

function graphIssueHelp(kind: string) {
  if (kind === "unresolved_markdown_link") return "This file links to a path that isn’t in Code Hangar’s list. The target was moved or removed, or it’s outside this project. Nothing here is broken by it, but the link won’t open.";
  if (kind === "ambiguous_markdown_link") return "The link matches more than one file in this project, so Code Hangar won’t guess which one was meant.";
  if (kind === "missing_model_reference") return "No model in Code Hangar’s list matches the name this workflow uses.";
  if (kind === "ambiguous_model_reference") return "Several models share this name, so Code Hangar can’t tell which one the workflow means.";
  if (kind === "duplicate_model_candidate") return "These model files have the same size and the same beginning. They’re possible duplicates until you compare every byte.";
  if (kind === "shared_cache_candidate") return "Other tools or projects probably use this cache too, so check it before cleaning anything up.";
  if (kind === "workflow_parse_error") return "This file couldn’t be read as a workflow, so Code Hangar can’t tell which models it uses.";
  return "Code Hangar couldn’t work out where this link points.";
}

interface ProjectSessionViewState {
  query: string;
  appFilter: string;
  scrollTop: number;
}

const projectSessionViewCache = new Map<number, ProjectSessionViewState>();

export function filterProjectSessions(
  sessions: SessionDiscoveryCandidate[],
  query: string,
  appFilter: string
): SessionDiscoveryCandidate[] {
  const needle = query.trim().toLowerCase();
  return [...sessions]
    .filter((session) => appFilter === "all" || sessionAppMeta(session).slug === appFilter)
    .filter((session) => {
      if (!needle) return true;
      return [
        session.displayName,
        // Match what the row shows (as Find projects does) and the raw text older versions saved.
        conversationSourceLabel(session.sourceLabel),
        session.sourceLabel,
        displayAppText(session.sessionKind),
        session.sessionKind,
        session.path,
        ...session.linkedProjectPaths
      ].some((value) => value.toLowerCase().includes(needle));
    })
    .sort((left, right) =>
      (right.modifiedMs ?? 0) - (left.modifiedMs ?? 0)
      || left.displayName.localeCompare(right.displayName)
    );
}

export function projectSessionAppOptions(sessions: SessionDiscoveryCandidate[]) {
  const options = new Map<string, { slug: string; label: string; count: number }>();
  for (const session of sessions) {
    const meta = sessionAppMeta(session);
    const current = options.get(meta.slug);
    options.set(meta.slug, {
      slug: meta.slug,
      label: meta.label,
      count: (current?.count ?? 0) + 1
    });
  }
  return [...options.values()].sort((left, right) => left.label.localeCompare(right.label));
}

export function ProjectSessionsHome({
  projectId,
  sessions,
  onOpenSession,
  onContextMenu,
  onFindSessions
}: {
  projectId: number | null;
  sessions: SessionDiscoveryCandidate[];
  onOpenSession: (session: SessionDiscoveryCandidate) => void;
  onContextMenu: SessionContextMenuHandler;
  onFindSessions: () => void;
}) {
  const cachedView = projectId == null ? null : projectSessionViewCache.get(projectId);
  const [sessionQuery, setSessionQuery] = useState(() => cachedView?.query ?? "");
  const [appFilter, setAppFilter] = useState(() => cachedView?.appFilter ?? "all");
  const [sessionLimit, setSessionLimit] = useState(LARGE_LIST_PAGE_SIZE);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const viewStateRef = useRef<ProjectSessionViewState>({
    query: cachedView?.query ?? "",
    appFilter: cachedView?.appFilter ?? "all",
    scrollTop: cachedView?.scrollTop ?? 0
  });
  const appOptions = useMemo(() => projectSessionAppOptions(sessions), [sessions]);
  const orderedSessions = useMemo(
    () => filterProjectSessions(sessions, sessionQuery, appFilter),
    [appFilter, sessionQuery, sessions]
  );
  const visibleSessions = orderedSessions.slice(0, sessionLimit);

  useEffect(() => {
    setSessionLimit(LARGE_LIST_PAGE_SIZE);
  }, [appFilter, projectId, sessionQuery]);

  useEffect(() => {
    if (appFilter !== "all" && !appOptions.some((option) => option.slug === appFilter)) {
      setAppFilter("all");
    }
  }, [appFilter, appOptions]);

  useEffect(() => {
    viewStateRef.current = { ...viewStateRef.current, query: sessionQuery, appFilter };
    if (projectId != null) projectSessionViewCache.set(projectId, viewStateRef.current);
  }, [appFilter, projectId, sessionQuery]);

  useLayoutEffect(() => {
    const scrollContainer = rootRef.current?.closest<HTMLElement>(".preview-surface");
    if (!scrollContainer || projectId == null) return;
    const restoreScroll = () => {
      scrollContainer.scrollTop = viewStateRef.current.scrollTop;
    };
    restoreScroll();
    const frame = window.requestAnimationFrame(restoreScroll);
    const rememberScroll = () => {
      viewStateRef.current = { ...viewStateRef.current, scrollTop: scrollContainer.scrollTop };
      projectSessionViewCache.set(projectId, viewStateRef.current);
    };
    scrollContainer.addEventListener("scroll", rememberScroll, { passive: true });
    return () => {
      window.cancelAnimationFrame(frame);
      rememberScroll();
      scrollContainer.removeEventListener("scroll", rememberScroll);
    };
  }, [projectId]);

  const clearFilters = () => {
    setSessionQuery("");
    setAppFilter("all");
  };

  return (
    <div className="project-home" ref={rootRef}>
      <div className="project-home-intro">
        <span>AI conversations</span>
        <div className="heading-with-help">
          <h2>AI conversations in this project</h2>
          <ConceptHelp concept="sessions" />
        </div>
        <p>Chats your AI tools saved on this PC while working in this project’s folder. Opening one only reads it, and secrets are hidden.</p>
      </div>
      {sessions.length > 0 ? (
        <div className="project-session-toolbar">
          <div className="project-session-search">
            <Search size={15} aria-hidden="true" />
            <input
              type="search"
              value={sessionQuery}
              onChange={(event) => setSessionQuery(event.target.value)}
              placeholder="Filter conversations…"
              aria-label="Filter this project’s conversations"
              data-help="Type part of a title, app or folder to narrow the list."
            />
            {sessionQuery ? (
              <button type="button" onClick={() => setSessionQuery("")} aria-label="Clear conversation search" data-help="Clear the conversation search and show every conversation again.">
                <X size={14} />
              </button>
            ) : null}
          </div>
          <select value={appFilter} onChange={(event) => setAppFilter(event.target.value)} aria-label="Show conversations from one app" data-help="Show only the conversations from one AI app.">
            <option value="all">All apps</option>
            {appOptions.map((option) => (
              <option key={option.slug} value={option.slug}>{option.label} ({option.count})</option>
            ))}
          </select>
          <span className="project-session-count" aria-live="polite">Showing {orderedSessions.length} of {sessions.length}</span>
        </div>
      ) : null}
      {sessions.length === 0 ? (
        <div className="project-session-empty">
          <strong>No AI conversations found for this project</strong>
          <span>Your AI apps may not have saved any here yet, or the list may be out of date, so some may be missing.</span>
          <button type="button" className="action-button" onClick={onFindSessions} data-help="Look again for conversations your AI apps saved on this PC, for all your projects. Nothing is sent anywhere.">
            <Search size={14} /> Find AI conversations
          </button>
        </div>
      ) : orderedSessions.length === 0 ? (
        <div className="project-session-empty">
          <strong>No matching conversations</strong>
          <span>Try another title or app.</span>
          <button type="button" className="secondary-button compact" onClick={clearFilters} data-help="Clear the search and the app filter.">Clear filters</button>
        </div>
      ) : (
        <div className="project-context-grid project-session-list">
          {visibleSessions.map((session) => {
            const meta = sessionAppMeta(session);
            const facts = sessionCardFacts(session);
            return (
              <button
                type="button"
                className="project-context-card session-card"
                key={`${session.sourceKind}-${session.path}`}
                onClick={() => onOpenSession(session)}
                onContextMenu={(event) => onContextMenu(session, event)}
                data-help={`${sessionCardHelp(session)} Right-click to open or copy its path.`}
              >
                <MessageSquare size={16} />
                <span>
                  <span className="row-title">
                    <strong>{session.displayName}</strong>
                    <span className={`app-badge app-badge--${meta.slug}`} title={`${meta.label} conversation`}>{meta.label}</span>
                  </span>
                  <small>{conversationSourceLabel(session.sourceLabel)}{session.modifiedMs != null ? ` · ${formatTimestamp(session.modifiedMs)}` : ""}</small>
                  <span className="session-facts" aria-label="About this conversation">
                    {facts.map((fact) => <small key={fact}>{fact}</small>)}
                  </span>
                </span>
              </button>
            );
          })}
          <ProgressiveListControls
            shown={visibleSessions.length}
            total={orderedSessions.length}
            noun="conversations"
            onMore={() => setSessionLimit((current) => nextProgressiveListLimit(current, orderedSessions.length))}
            onAll={() => setSessionLimit(orderedSessions.length)}
          />
        </div>
      )}
    </div>
  );
}

export function sessionCardFacts(session: SessionDiscoveryCandidate): string[] {
  return [session.linkedProjectPaths.length ? "Linked by its folder" : "No folder recorded"];
}

export function sessionCardHelp(session: SessionDiscoveryCandidate): string {
  const linkedPath = session.linkedProjectPaths[0] ? ` Project folder: ${displayLocalPath(session.linkedProjectPaths[0])}.` : "";
  return `Open ${session.displayName}. ${conversationSourceLabel(session.sourceLabel)} · ${displayAppText(session.sessionKind)}. ${sessionAssociationHelp(session.association)} Saved at: ${displayLocalPath(session.path)}.${linkedPath}`;
}

function sessionAssociationHelp(association: string) {
  if (association === "registered_project") return "Code Hangar linked it to this project because it worked in a folder you added. The link comes from folder paths, so it isn’t certain.";
  if (association === "unregistered_project_reference") return "It mentions a folder you haven’t added to Code Hangar.";
  if (association === "loose_session") return "No project folder is recorded in it.";
  return "An AI conversation saved on this PC.";
}
