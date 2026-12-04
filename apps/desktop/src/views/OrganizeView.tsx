import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Boxes,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  FolderTree,
  HardDrive,
  Layers,
  ListChecks
} from "lucide-react";
import { api } from "../api";
import { onlyExampleProjects, onlyExampleProjectsText } from "../projectVisibility";
import type { DuplicateCandidates, OrphanCandidate, OrphanCandidates, ProjectSummary } from "../types";
import { formatBytes, formatBytesAtLeast } from "../ui";
import {
  ORGANIZE_MODEL_FILE_PREVIEW,
  ORGANIZE_MODEL_LOCATION_PREVIEW,
  organizeDisclosureItems,
  organizeInventoryFingerprint,
  organizeModelConfidenceLabel,
  organizeModelResultCounts,
  organizeProjectReviewSummary,
  organizeProjectReviewReason,
  splitProjectsForLocationReview
} from "./organize-helpers";

type OrganizeTab = "models" | "projects";

interface OrganizeSessionCache {
  inventoryFingerprint: string | null;
  tab: OrganizeTab;
  models: OrphanCandidates | null;
  duplicates: DuplicateCandidates | null;
  loaded: boolean;
  dupRequested: boolean;
  showAllModelGroups: boolean;
  expandedModelGroups: string[];
  fullyShownModelGroups: string[];
}

let organizeSessionCache: OrganizeSessionCache = {
  inventoryFingerprint: null,
  tab: "projects",
  models: null,
  duplicates: null,
  loaded: false,
  dupRequested: false,
  showAllModelGroups: false,
  expandedModelGroups: [],
  fullyShownModelGroups: []
};

/** Parse a Windows/WSL path into a drive/root + the parent folder, for location grouping. */
function locationOf(path: string): { drive: string; parent: string } {
  const normalized = path.replace(/\//g, "\\").replace(/^\\\\\?\\/i, "");
  const segments = normalized.split("\\").filter(Boolean);
  const drive = segments[0] ?? "(unknown)";
  const parent = segments.length > 1 ? segments.slice(0, -1).join("\\") : drive;
  return { drive, parent };
}

function groupBy<T>(items: T[], key: (item: T) => string): Map<string, T[]> {
  const map = new Map<string, T[]>();
  for (const item of items) {
    const k = key(item);
    const list = map.get(k) ?? [];
    list.push(item);
    map.set(k, list);
  }
  return map;
}

function toggledStringSet(values: ReadonlySet<string>, value: string): Set<string> {
  const next = new Set(values);
  if (next.has(value)) next.delete(value);
  else next.add(value);
  return next;
}

/**
 * Storage overview — a cross-project view of (a) model files nothing links to and their
 * possible duplicates and (b) projects grouped by the folder they sit in, so the user can
 * SEE where space goes. Read-only: every action routes into the existing flows (open a
 * file, run a cleanup check in Review & clean, compare in Duplicate files).
 */
export function OrganizeView({
  active,
  projects,
  onOpenNode,
  onSafeManageProject,
  onReviewNode,
  onOpenDuplicates
}: {
  active: boolean;
  projects: ProjectSummary[];
  onOpenNode: (nodeId: number, projectId: number) => void;
  /** Runs a cleanup check on the whole project. */
  onSafeManageProject: (projectId: number) => void;
  /** Runs a cleanup check on one file (a model file listed here). */
  onReviewNode?: (nodeId: number, projectId: number, label: string) => void;
  /** Opens Duplicate files, where every byte can be compared. */
  onOpenDuplicates?: () => void;
}) {
  const inventoryFingerprint = organizeInventoryFingerprint(projects);
  const includeFixtureProjects = projects.some((project) => project.source === "fixture");
  const cachedSession = organizeSessionCache.inventoryFingerprint === inventoryFingerprint
    ? organizeSessionCache
    : null;
  const [tab, setTab] = useState<OrganizeTab>(() => cachedSession?.tab ?? "projects");
  const [models, setModels] = useState<OrphanCandidates | null>(() => cachedSession?.models ?? null);
  const [duplicates, setDuplicates] = useState<DuplicateCandidates | null>(() => cachedSession?.duplicates ?? null);
  const [loading, setLoading] = useState(false);
  const [loaded, setLoaded] = useState(() => cachedSession?.loaded ?? false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [scanSeconds, setScanSeconds] = useState(0);
  const [dupLoading, setDupLoading] = useState(false);
  const [dupRequested, setDupRequested] = useState(() => cachedSession?.dupRequested ?? false);
  const [dupError, setDupError] = useState<string | null>(null);
  const [showAllModelGroups, setShowAllModelGroups] = useState(() => cachedSession?.showAllModelGroups ?? false);
  const [expandedModelGroups, setExpandedModelGroups] = useState(
    () => new Set(cachedSession?.expandedModelGroups ?? [])
  );
  const [fullyShownModelGroups, setFullyShownModelGroups] = useState(
    () => new Set(cachedSession?.fullyShownModelGroups ?? [])
  );
  const modelScanRun = useRef(0);
  const duplicateScanRun = useRef(0);
  const previousInventoryFingerprint = useRef(inventoryFingerprint);

  useEffect(() => () => {
    modelScanRun.current += 1;
    duplicateScanRun.current += 1;
  }, []);

  useEffect(() => {
    if (previousInventoryFingerprint.current !== inventoryFingerprint) {
      previousInventoryFingerprint.current = inventoryFingerprint;
      modelScanRun.current += 1;
      duplicateScanRun.current += 1;
      setModels(null);
      setDuplicates(null);
      setLoading(false);
      setLoaded(false);
      setLoadError(null);
      setScanSeconds(0);
      setDupLoading(false);
      setDupRequested(false);
      setDupError(null);
      setShowAllModelGroups(false);
      setExpandedModelGroups(new Set());
      setFullyShownModelGroups(new Set());
      organizeSessionCache = {
        inventoryFingerprint,
        tab,
        models: null,
        duplicates: null,
        loaded: false,
        dupRequested: false,
        showAllModelGroups: false,
        expandedModelGroups: [],
        fullyShownModelGroups: []
      };
      return;
    }

    organizeSessionCache = {
      inventoryFingerprint,
      tab,
      models,
      duplicates,
      loaded,
      dupRequested,
      showAllModelGroups,
      expandedModelGroups: Array.from(expandedModelGroups),
      fullyShownModelGroups: Array.from(fullyShownModelGroups)
    };
  }, [
    inventoryFingerprint,
    tab,
    models,
    duplicates,
    loaded,
    dupRequested,
    showAllModelGroups,
    expandedModelGroups,
    fullyShownModelGroups
  ]);

  useEffect(() => {
    if (!loading) return;
    const startedAt = Date.now();
    setScanSeconds(0);
    const id = window.setInterval(
      () => setScanSeconds(Math.max(1, Math.round((Date.now() - startedAt) / 1000))),
      1_000
    );
    return () => window.clearInterval(id);
  }, [loading]);

  const loadModelCandidates = useCallback(() => {
    if (!active || loading) return;
    const run = modelScanRun.current + 1;
    modelScanRun.current = run;
    setLoading(true);
    setLoadError(null);
    setLoaded(false);
    setModels(null);
    setShowAllModelGroups(false);
    setExpandedModelGroups(new Set());
    setFullyShownModelGroups(new Set());
    // The duplicate-model scan partial-hashes model files across the WHOLE inventory and is heavy
    // enough to stall the app on large, model-rich disks, so it remains on-demand below.
    void api
      .orphanAssetCandidates({ assetKind: "model", minConfidence: "Low", includePartial: true, limit: 1000, includeFixtureProjects })
      .then((modelResult) => {
        if (modelScanRun.current !== run) return;
        setModels(modelResult);
        setLoaded(true);
      })
      // Handle the rejection locally: without this the model scan failing leaves the tab stuck
      // blank (no spinner, no empty-state) and raises an unhandled promise rejection.
      .catch((error: unknown) => {
        if (modelScanRun.current !== run) return;
        setLoadError(error instanceof Error ? error.message : String(error));
      })
      .finally(() => {
        if (modelScanRun.current === run) setLoading(false);
      });
  }, [active, includeFixtureProjects, loading]);

  const findDuplicates = useCallback(() => {
    if (dupLoading) return;
    const run = duplicateScanRun.current + 1;
    duplicateScanRun.current = run;
    setDupLoading(true);
    setDupRequested(true);
    setDupError(null);
    void api
      .duplicateCandidates({ fileKind: "model", limit: 400, includeFixtureProjects })
      .then((dupResult) => {
        if (duplicateScanRun.current === run) setDuplicates(dupResult);
      })
      .catch((error: unknown) => {
        if (duplicateScanRun.current === run) {
          setDupError(error instanceof Error ? error.message : String(error));
        }
      })
      .finally(() => {
        if (duplicateScanRun.current === run) setDupLoading(false);
      });
  }, [dupLoading, includeFixtureProjects]);

  const modelGroups = useMemo(() => {
    const candidates = models?.candidates ?? [];
    const grouped = groupBy(candidates, (candidate) => locationOf(candidate.path).parent);
    return Array.from(grouped.entries())
      .map(([parent, items]) => ({
        parent,
        items,
        bytes: items.reduce((sum, item) => sum + (item.physicalBytes ?? 0), 0)
      }))
      .sort((a, b) => b.bytes - a.bytes);
  }, [models]);

  const visibleModelGroups = useMemo(
    () => organizeDisclosureItems(modelGroups, showAllModelGroups, ORGANIZE_MODEL_LOCATION_PREVIEW),
    [modelGroups, showAllModelGroups]
  );

  const projectGroups = useMemo(() => {
    const real = projects.filter((project) => project.source !== "fixture");
    const grouped = groupBy(real, (project) => {
      const { drive, parent } = locationOf(project.path);
      return parent || drive;
    });
    return Array.from(grouped.entries())
      .map(([parent, items]) => ({ parent, items: items.sort((a, b) => a.name.localeCompare(b.name)) }))
      .sort((a, b) => b.items.length - a.items.length || a.parent.localeCompare(b.parent));
  }, [projects]);
  const projectReviewSummary = useMemo(() => organizeProjectReviewSummary(projects), [projects]);

  return (
    <section className="pane-section compact organize-view">
      <div className="organize-tabs">
        <button type="button" className={tab === "models" ? "active" : ""} onClick={() => setTab("models")} data-help="Large AI model files (checkpoints, GGUF, safetensors) that nothing in your projects links to, grouped by folder, plus possible duplicates.">
          <Boxes size={14} /> Model files
        </button>
        <button type="button" className={tab === "projects" ? "active" : ""} onClick={() => setTab("projects")} data-help="Your projects grouped by the folder they're in. Projects without project docs come first.">
          <FolderTree size={14} /> Projects by location
        </button>
      </div>

      {tab === "models" ? (
        <div className="organize-body">
          {!loaded && !loading && !loadError ? (
            <div className="organize-start-panel" data-help="This can take a while when you have many models, so it runs only when you ask. Projects by location is ready straight away.">
              <strong>Find model files nothing links to</strong>
              <p>Looks for large AI model files (checkpoints, GGUF, safetensors) that no project links to. It reads Code Hangar's list only. Nothing is moved or deleted.</p>
              <button type="button" className="action-button" data-help="Looks through Code Hangar's list for model files with no known links. It reads the list only and changes nothing." onClick={() => void loadModelCandidates()}>
                Find model files
              </button>
            </div>
          ) : null}
          {loading ? (
            <div className="organize-loading-panel" data-help="Reading Code Hangar's list for model files. You can switch tabs while it runs.">
              <strong>Looking for model files…{scanSeconds > 0 ? ` ${scanSeconds}s` : ""}</strong>
              <span>This can take a while when you have many models. You can look at Projects by location meanwhile.</span>
              <button type="button" className="secondary-button slim" data-help="Switch to Projects by location. The search for model files keeps running." onClick={() => setTab("projects")}>Show projects by location</button>
            </div>
          ) : null}
          {loadError ? (
            <div className="organize-start-panel warning-card">
              <strong>Couldn't finish looking for model files</strong>
              <p>{loadError}</p>
              <button type="button" className="secondary-button slim" data-help="Look for model files again. It reads Code Hangar's list only." onClick={() => void loadModelCandidates()}>Try again</button>
            </div>
          ) : null}
          {loaded ? (
            <ModelSearchSummary models={models} folderCount={modelGroups.length} duplicateSets={duplicates?.groups.length ?? 0} />
          ) : null}
          {loaded && modelGroups.length > 0 ? (
            <p className="organize-result-note">
              Open a folder to see its first {ORGANIZE_MODEL_FILE_PREVIEW} files. Nothing here means a model is safe to delete.
            </p>
          ) : null}
          {loaded && modelGroups.length === 0 ? (
            <p className="muted result-empty">No model files without known links found. Code Hangar only sees files in projects you've added.</p>
          ) : null}
          {visibleModelGroups.map((group) => (
            <ModelLocationGroup
              expanded={expandedModelGroups.has(group.parent)}
              fullyShown={fullyShownModelGroups.has(group.parent)}
              group={group}
              key={group.parent}
              onOpenNode={onOpenNode}
              onSafeManageProject={onSafeManageProject}
              onReviewNode={onReviewNode}
              onToggleExpanded={() => {
                setExpandedModelGroups((values) => toggledStringSet(values, group.parent));
              }}
              onToggleFullyShown={() => {
                setFullyShownModelGroups((values) => toggledStringSet(values, group.parent));
              }}
            />
          ))}
          {modelGroups.length > ORGANIZE_MODEL_LOCATION_PREVIEW ? (
            <button
              type="button"
              className="secondary-button organize-disclosure-button"
              data-help="Show or hide the rest of the folders that hold model files."
              onClick={() => setShowAllModelGroups((value) => !value)}
            >
              {showAllModelGroups ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
              {showAllModelGroups
                ? `Show only the first ${ORGANIZE_MODEL_LOCATION_PREVIEW} folders`
                : `Show ${modelGroups.length - ORGANIZE_MODEL_LOCATION_PREVIEW} more folders`}
            </button>
          ) : null}
          {loaded ? (
            <section className="organize-group" data-help="Each set has model files of the same size and the same beginning. Compare every byte in Duplicate files before you decide what to keep.">
              <header className="organize-group-head">
                <Layers size={13} />
                <strong>Possible duplicate model files</strong>
                {duplicates ? <span>{duplicates.groups.length}</span> : null}
              </header>
              {!dupRequested ? (
                <button type="button" className="secondary-button slim" onClick={findDuplicates} data-help="Compares the size and the first part of same-size model files. It reads files only when you press this, and changes nothing.">Find possible duplicates</button>
              ) : null}
              {dupLoading ? <small className="muted">Looking for possible duplicates…</small> : null}
              {dupError ? <small className="muted">Couldn't look for duplicates: {dupError}</small> : null}
              {dupRequested && !dupLoading && !dupError && duplicates && duplicates.groups.length === 0 ? (
                <small className="muted">No possible duplicates found among model files.</small>
              ) : null}
              {(duplicates?.groups ?? []).slice(0, 30).map((group) => (
                <div className="organize-row" key={group.id}>
                  <div>
                    <strong>{group.memberCount} files · {formatBytes(group.sizeBytes)} each</strong>
                    <small>{group.members.map((member) => member.projectName).filter((value, index, self) => self.indexOf(value) === index).join(", ")}</small>
                  </div>
                  <div className="organize-row-actions">
                    <small>{group.physicalBytes != null ? `about ${formatBytes(group.physicalBytes)} on disk` : "Space on disk not known yet"}</small>
                    <button type="button" className="secondary-button slim" data-help="Open the first file in this group. The other files stay listed here." onClick={() => group.members[0] && onOpenNode(group.members[0].nodeId, group.members[0].projectId)}>Open first file</button>
                  </div>
                </div>
              ))}
              {onOpenDuplicates && duplicates && duplicates.groups.length > 0 ? (
                <button type="button" className="secondary-button slim organize-duplicates-link" data-help="Opens Duplicate files, where you can compare every byte of these copies. Comparing changes nothing." onClick={onOpenDuplicates}>Compare in Duplicate files</button>
              ) : null}
            </section>
          ) : null}
        </div>
      ) : (
        <div className="organize-body">
          {projectGroups.length === 0 ? <p className="muted result-empty">{onlyExampleProjects(projects) ? onlyExampleProjectsText("see where they are on disk") : "No projects added yet. Add your projects to see where they are on disk."}</p> : null}
          {projectGroups.length > 0 ? (
            <div
              className="organize-summary organize-project-summary"
              data-help={`${projectReviewSummary.mapped} of your projects have project docs and ${projectReviewSummary.needsReview} don't. They're spread across ${projectGroups.length} folders.`}
            >
              <span><strong>{projectReviewSummary.total}</strong> projects</span>
              <span><strong>{projectGroups.length}</strong> folders</span>
              <span><strong>{projectReviewSummary.mapped}</strong> with project docs</span>
              <span className={projectReviewSummary.needsReview > 0 ? "attention" : undefined}><strong>{projectReviewSummary.needsReview}</strong> without</span>
              <div
                className="organize-project-progress"
                role="progressbar"
                aria-label="Projects with project docs"
                aria-valuemin={0}
                aria-valuemax={projectReviewSummary.total}
                aria-valuenow={projectReviewSummary.mapped}
              >
                <span style={{ width: `${projectReviewSummary.progress}%` }} />
              </div>
            </div>
          ) : null}
          {projectGroups.map((group) => (
            <ProjectLocationGroup
              group={group}
              key={group.parent}
              onSafeManageProject={onSafeManageProject}
            />
          ))}
        </div>
      )}
    </section>
  );
}

export function ModelSearchSummary({ models, folderCount, duplicateSets }: {
  models: OrphanCandidates | null;
  folderCount: number;
  duplicateSets: number;
}) {
  const modelResultCounts = organizeModelResultCounts(models);
  const shownBytes = models?.candidates.reduce((sum, item) => sum + (item.physicalBytes ?? 0), 0) ?? 0;
  return (
    <div className="organize-summary" data-help="Nothing in your projects links to these model files, as far as Code Hangar can tell. That's a hint, not proof: another program may still need them.">
      <span>
        <strong>{modelResultCounts.total}</strong> model file{modelResultCounts.total === 1 ? "" : "s"} with no known links · {folderCount} folder{folderCount === 1 ? "" : "s"}
      </span>
      <span>
        {modelResultCounts.limited ? `Showing ${modelResultCounts.shown} of ${modelResultCounts.total} · ` : ""}{formatBytes(shownBytes)} in the files shown
      </span>
      {duplicateSets > 0 ? (
        <span><strong>{duplicateSets}</strong> set{duplicateSets === 1 ? "" : "s"} of possible duplicates</span>
      ) : null}
    </div>
  );
}

function ModelLocationGroup({
  expanded,
  fullyShown,
  group,
  onOpenNode,
  onSafeManageProject,
  onReviewNode,
  onToggleExpanded,
  onToggleFullyShown
}: {
  expanded: boolean;
  fullyShown: boolean;
  group: { parent: string; items: OrphanCandidate[]; bytes: number };
  onOpenNode: (nodeId: number, projectId: number) => void;
  onSafeManageProject: (projectId: number) => void;
  onReviewNode?: (nodeId: number, projectId: number, label: string) => void;
  onToggleExpanded: () => void;
  onToggleFullyShown: () => void;
}) {
  const visibleItems = organizeDisclosureItems(group.items, fullyShown, ORGANIZE_MODEL_FILE_PREVIEW);

  return (
    <section className="organize-group" data-help={`${group.items.length} model file${group.items.length === 1 ? "" : "s"} with no known links in this folder, ${formatBytes(group.bytes)} in total.`}>
      <button
        type="button"
        className="organize-group-head organize-group-toggle"
        aria-expanded={expanded}
        data-help="Show or hide the model files in this folder."
        onClick={onToggleExpanded}
      >
        <ChevronRight className="organize-group-chevron" size={14} />
        <HardDrive size={13} />
        <strong title={group.parent}>{group.parent}</strong>
        <span>{group.items.length} file{group.items.length === 1 ? "" : "s"} · {formatBytes(group.bytes)}</span>
      </button>
      {expanded ? (
        <div className="organize-group-content">
          {visibleItems.map((model) => (
            <div className="organize-row" key={model.nodeId}>
              <div>
                <strong>{model.displayName}</strong>
                <small>{model.projectName} · {organizeModelConfidenceLabel(model.confidence)}{model.footprintPartial ? " · not fully scanned" : ""}</small>
              </div>
              <div className="organize-row-actions">
                <small title={model.footprintPartial ? "Not fully scanned. The real size may be larger." : undefined}>{formatBytesAtLeast(model.physicalBytes, model.footprintPartial)}</small>
                <button type="button" className="secondary-button slim" data-help="Opens this model file. Opening it only reads it." onClick={() => onOpenNode(model.nodeId, model.projectId)}>Open</button>
                <button
                  type="button"
                  className="secondary-button slim"
                  data-help={onReviewNode ? "Runs a cleanup check on just this file in Review & clean: what links to it and what it shares. Checking changes nothing." : "Runs a cleanup check on this file's project in Review & clean. Checking changes nothing."}
                  onClick={() => onReviewNode ? onReviewNode(model.nodeId, model.projectId, model.displayName) : onSafeManageProject(model.projectId)}
                >
                  Review &amp; clean
                </button>
              </div>
            </div>
          ))}
          {group.items.length > ORGANIZE_MODEL_FILE_PREVIEW ? (
            <button
              type="button"
              className="organize-file-disclosure"
              data-help="Show or hide the rest of the model files in this folder."
              onClick={onToggleFullyShown}
            >
              {fullyShown ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
              {fullyShown
                ? `Show only the first ${ORGANIZE_MODEL_FILE_PREVIEW} files`
                : `Show all ${group.items.length} files in this folder`}
            </button>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}

function ProjectLocationGroup({
  group,
  onSafeManageProject
}: {
  group: { parent: string; items: ProjectSummary[] };
  onSafeManageProject: (projectId: number) => void;
}) {
  const { needsReview, mapped } = splitProjectsForLocationReview(group.items);
  const hasReviewItems = needsReview.length > 0;
  return (
    <section className="organize-group" data-help={`${group.items.length} project${group.items.length === 1 ? "" : "s"} in this folder. Projects without project docs come first; the others are listed below.`}>
      <header className="organize-group-head">
        <HardDrive size={13} />
        <strong title={group.parent}>{group.parent}</strong>
        <span>{group.items.length} project{group.items.length === 1 ? "" : "s"} · {hasReviewItems ? `${needsReview.length} without project docs` : "all have project docs"}</span>
      </header>
      {needsReview.map((project) => (
        <ProjectLocationRow project={project} key={project.id} onSafeManageProject={onSafeManageProject} />
      ))}
      {mapped.length ? (
        <details className="organize-subgroup">
          <summary data-help="Show the projects in this folder that have project docs, such as a README or AGENTS.md.">Projects with project docs ({mapped.length})</summary>
          {mapped.map((project) => (
            <ProjectLocationRow project={project} key={project.id} onSafeManageProject={onSafeManageProject} subdued />
          ))}
        </details>
      ) : null}
    </section>
  );
}

function ProjectLocationRow({
  project,
  onSafeManageProject,
  subdued = false
}: {
  project: ProjectSummary;
  onSafeManageProject: (projectId: number) => void;
  subdued?: boolean;
}) {
  const reason = organizeProjectReviewReason(project);
  const contextLabel = `${project.contextCount ?? 0} project doc${project.contextCount === 1 ? "" : "s"}`;
  return (
    <div className={`organize-row${reason ? " attention" : ""}${subdued ? " subdued" : ""}`}>
      <div>
        <strong>{project.name}</strong>
        <small>{project.app ?? "App not known"} · {reason ?? contextLabel}</small>
      </div>
      <div className="organize-row-actions">
        {reason ? <span className="organize-flag" data-help="This project has no project docs (like a README or AGENTS.md), so it may be harder to understand. It's a reason to look, not to delete.">No project docs</span> : null}
        <button type="button" className="secondary-button slim organize-review-button" data-help="Runs a cleanup check on this project in Review & clean: what it uses, shares and keeps private. Checking changes nothing." onClick={() => onSafeManageProject(project.id)}>
          <ListChecks size={13} />
          Check
        </button>
      </div>
    </div>
  );
}
