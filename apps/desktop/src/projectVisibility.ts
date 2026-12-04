import { projectAppMetas } from "./app-meta";
import type { ProjectScanState, ProjectSummary, QuickOpenResult } from "./types";

export type DemoProjectPreference = boolean | null;
export type ProjectSort = "name" | "size" | "recent";
export type ProjectStatusFilter = "all" | "ready" | "scanning" | "needs-scan";
export type ProjectStatusBucket = Exclude<ProjectStatusFilter, "all">;

interface SidebarProjectOptions {
  sort: ProjectSort;
  appFilter: string;
  statusFilter: ProjectStatusFilter;
  query?: string;
  archivedProjectIds?: ReadonlySet<number>;
  recencyByProjectId?: ReadonlyMap<number, number>;
  getStatusBucket?: (project: ProjectSummary) => ProjectStatusBucket;
}

interface ProjectSidebarQueryContext {
  statusBucket?: ProjectStatusBucket;
  archived?: boolean;
}

export interface OrderedSidebarProjects {
  active: ProjectSummary[];
  archived: ProjectSummary[];
  all: ProjectSummary[];
}

interface CompactSidebarProjectOptions {
  limit: number;
  selectedProjectId?: number | null;
}

export interface CompactSidebarProjectList<T> {
  projects: T[];
  hiddenCount: number;
  compacted: boolean;
}

export type ProjectSearchKeyAction = "open-first" | "clear" | "none";
export type QuickOpenSearchStatus = "idle" | "loading" | "error";

interface ArchivedProjectVisibilityOptions {
  isArchived: boolean;
  archivedCollapsed: boolean;
  isSelected: boolean;
}

export function isDemoProject(project: ProjectSummary) {
  return project.source === "fixture";
}

/**
 * The empty-state line for a place that counts only the person's own projects,
 * when the example projects are the only ones in the list (first-use review,
 * 27 Nov 2026): "No projects yet" beside three listed examples read as a bug.
 * `goal` finishes "Add your own to …".
 */
export function onlyExampleProjectsText(goal: string) {
  return `Only the example projects so far. Add your own to ${goal}.`;
}

/** True when the list holds example projects and none of the person's own. */
export function onlyExampleProjects(projects: readonly ProjectSummary[]) {
  return projects.length > 0 && projects.every(isDemoProject);
}

/** The status line at start when the examples are hidden and no project of the person's own is added. */
export const EXAMPLES_HIDDEN_NO_PROJECTS_TEXT = "The example projects are hidden, and none of your own are added yet. Add your projects to get started.";

export function shouldShowDemoProjects(projects: ProjectSummary[], preference: DemoProjectPreference) {
  if (preference !== null) return preference;
  return projects.every(isDemoProject);
}

export function visibleProjects(projects: ProjectSummary[], preference: DemoProjectPreference) {
  return shouldShowDemoProjects(projects, preference)
    ? projects
    : projects.filter((project) => !isDemoProject(project));
}

export function visibleProjectItems<T extends { projectId: number }>(
  items: T[],
  projects: ProjectSummary[],
  preference: DemoProjectPreference
) {
  const visibleProjectIds = new Set(visibleProjects(projects, preference).map((project) => project.id));
  return items.filter((item) => visibleProjectIds.has(item.projectId));
}

export function composeQuickOpenResults(
  query: string,
  fileResults: QuickOpenResult[],
  projects: ProjectSummary[],
  preference: DemoProjectPreference
) {
  const visibleProjectIds = new Set(visibleProjects(projects, preference).map((project) => project.id));
  const visibleFiles = fileResults.filter((item) => visibleProjectIds.has(item.projectId));
  const projectResults = visibleProjects(projects, preference)
    .map((project) => ({ project, score: scoreQuickOpenProject(project, query) }))
    .filter((item) => item.score > 0)
    .map(({ project, score }): QuickOpenResult => ({
      nodeId: project.id,
      projectId: project.id,
      label: project.name,
      path: project.path,
      itemKind: "project",
      score
    }));

  return [...projectResults, ...visibleFiles]
    .sort((left, right) => (
      right.score - left.score
      || kindRank(left.itemKind) - kindRank(right.itemKind)
      || left.label.localeCompare(right.label)
    ))
    .slice(0, 20);
}

export function starterQuickOpenResults(
  projects: ProjectSummary[],
  selectedProjectId?: number | null,
  limit = 8
): QuickOpenResult[] {
  if (limit <= 0 || projects.length === 0) return [];
  const selectedProject = selectedProjectId == null
    ? null
    : projects.find((project) => project.id === selectedProjectId) ?? null;
  const rankedProjects = projects
    .filter((project) => project.id !== selectedProject?.id)
    .sort((left, right) => (
      starterProjectRank(right) - starterProjectRank(left)
      || left.name.localeCompare(right.name)
    ));
  const orderedProjects = selectedProject ? [selectedProject, ...rankedProjects] : rankedProjects;
  return orderedProjects.slice(0, limit).map((project, index) => ({
    nodeId: project.id,
    projectId: project.id,
    label: project.name,
    path: project.path,
    itemKind: "project",
    score: 1_000 - index
  }));
}

export function quickOpenSearchMessage(
  query: string,
  resultCount: number,
  status: QuickOpenSearchStatus
) {
  const trimmedLength = query.trim().length;
  if (trimmedLength === 0) return null;
  if (status === "loading") return "Searching your files…";
  if (status === "error") {
    return resultCount > 0
      ? "Couldn't search files right now. Matching projects are still shown."
      : "Couldn't search files right now. Try again.";
  }
  if (trimmedLength < 2 && resultCount === 0) return "Type one more letter to search files too.";
  if (resultCount === 0) return "No projects or files match. Files that aren't scanned yet can't be found.";
  return null;
}

export function orderSidebarProjects(projects: ProjectSummary[], options: SidebarProjectOptions): OrderedSidebarProjects {
  const archivedProjectIds = options.archivedProjectIds ?? new Set<number>();
  const getStatusBucket = options.getStatusBucket ?? ((project: ProjectSummary) => projectStatusBucketFromScanState(project.scanState ?? "scanned"));
  const matches = (project: ProjectSummary) => {
    const statusBucket = getStatusBucket(project);
    if (options.appFilter !== "all" && !projectAppMetas(project).some((meta) => meta.slug === options.appFilter)) return false;
    if (options.statusFilter !== "all" && statusBucket !== options.statusFilter) return false;
    return projectMatchesSidebarQuery(project, options.query ?? "", {
      statusBucket,
      archived: archivedProjectIds.has(project.id)
    });
  };
  const comparator = (a: ProjectSummary, b: ProjectSummary) => {
    if (options.sort === "size") {
      const diff = (b.contextCount ?? 0) - (a.contextCount ?? 0);
      if (diff !== 0) return diff;
    } else if (options.sort === "recent") {
      const diff = (options.recencyByProjectId?.get(b.id) ?? 0) - (options.recencyByProjectId?.get(a.id) ?? 0);
      if (diff !== 0) return diff;
    }
    return a.name.localeCompare(b.name);
  };
  const visible = projects.filter(matches);
  const active = visible.filter((project) => !archivedProjectIds.has(project.id)).sort(comparator);
  const archived = visible.filter((project) => archivedProjectIds.has(project.id)).sort(comparator);
  return { active, archived, all: [...active, ...archived] };
}

export function projectMatchesSidebarQuery(
  project: ProjectSummary,
  query: string,
  context: ProjectSidebarQueryContext = {}
) {
  const tokens = normalizeProjectSearchText(query).split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return true;
  const appLabels = projectAppMetas(project).flatMap((meta) => [meta.slug, meta.label]);
  const statusBucket = context.statusBucket ?? projectStatusBucketFromScanState(project.scanState ?? "scanned");
  // Old words stay as keywords so people who learned them still find the same projects.
  const statusKeywords = statusBucket === "needs-scan" ? ["needs scan", "needs-scan", "outdated", "not scanned yet"] : [statusBucket];
  const catalogKeywords = [
    ...statusKeywords,
    context.archived === true ? "archived" : context.archived === false ? "active" : "",
    project.pinned ? "pinned favorite favourite" : "",
    project.protectedLevel ? `protected ${project.protectedLevel}` : "",
    project.isCurrent ? "current" : "",
    isDemoProject(project) ? "demo example" : ""
  ];
  const haystack = [
    project.name,
    project.antigravityName ?? "",
    folderName(project.path),
    project.path,
    project.app ?? "",
    ...(project.apps ?? []),
    ...appLabels,
    ...catalogKeywords
  ].join("\n");
  const normalizedHaystack = normalizeProjectSearchText(haystack);
  return tokens.every((token) => normalizedHaystack.includes(token));
}

/**
 * Folds text for search. NFKD plus mark-stripping handles every script that
 * decomposes \u2014 Greek and Cyrillic included \u2014 and the table after it handles the
 * Latin letters that do not decompose at all (\u00f8, \u0142, \u00df, \u00e6, \u00f0, \u0131...), which is
 * where this used to quietly disagree with the database.
 *
 * The database folds the same way in `hangar-nav::fold_search_text`, minus the
 * NFKD pass it cannot do offline. `fixtures/search/fold-corpus.json` holds the
 * cases both sides must agree on, and both test suites read it: a fold the
 * frontend widens and the backend does not is a project you can find in the
 * sidebar and not in quick open.
 *
 * `toLowerCase` rather than `toLocaleLowerCase` on purpose \u2014 the locale-aware
 * one turns "I" into "\u0131" on a Turkish host, which would make the same query
 * behave differently on two machines and differently from the backend.
 */
export function foldSearchText(value: string) {
  return value
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[\u00e6\u0153\u00f8\u0111\u00f0\u0127\u0131\u0133\u0138\u0140\u0142\u014b\u00df\u00fe\u0167]/g, (letter) => LATIN_WITHOUT_DIACRITIC[letter] ?? letter)
    .trim();
}

const LATIN_WITHOUT_DIACRITIC: Record<string, string> = {
  "\u00e6": "ae",
  "\u0153": "oe",
  "\u00f8": "o",
  "\u0111": "d",
  "\u00f0": "d",
  "\u0127": "h",
  "\u0131": "i",
  "\u0133": "ij",
  "\u0138": "k",
  "\u0140": "l",
  "\u0142": "l",
  "\u014b": "n",
  "\u00df": "ss",
  "\u00fe": "th",
  "\u0167": "t"
};

function normalizeProjectSearchText(value: string) {
  return foldSearchText(value);
}

export function projectStatusBucketFromScanState(state: ProjectScanState): ProjectStatusBucket {
  if (state === "scanning") return "scanning";
  if (state === "outdated") return "needs-scan";
  return "ready";
}

export function resolveProjectScanState(
  scanState: ProjectScanState | null | undefined,
  watchState: string | null | undefined,
  rootScanning: boolean,
  cachedScannedProject: boolean
): ProjectScanState {
  if (rootScanning) return "scanning";
  if (watchState === "empty") return "scanned";
  if (watchState === "stale" || watchState === "missing" || watchState === "needs_scan") {
    return "outdated";
  }
  if (cachedScannedProject) return "outdated";
  return scanState ?? "scanned";
}

export function projectWatchLabel(state: string) {
  switch (state) {
    case "stale":
      return "Changed since last scan";
    case "missing":
      return "Folder not found";
    case "needs_scan":
      return "Not scanned yet";
    case "empty":
      return "Empty folder";
    default:
      return state;
  }
}

export function projectSearchKeyAction(key: string, query: string, resultCount: number): ProjectSearchKeyAction {
  if (key === "Enter" && query.trim().length > 0 && resultCount > 0) return "open-first";
  if (key === "Escape" && query.trim().length > 0) return "clear";
  return "none";
}

export function shouldRenderProjectRow({
  isArchived,
  archivedCollapsed,
  isSelected
}: ArchivedProjectVisibilityOptions) {
  return !isArchived || !archivedCollapsed || isSelected;
}

export function compactSidebarProjects<T extends { id: number }>(
  projects: T[],
  options: CompactSidebarProjectOptions
): CompactSidebarProjectList<T> {
  const limit = Math.max(0, Math.floor(options.limit));
  if (limit === 0) {
    return { projects: [], hiddenCount: projects.length, compacted: projects.length > 0 };
  }
  if (projects.length <= limit) {
    return { projects, hiddenCount: 0, compacted: false };
  }
  const visible = projects.slice(0, limit);
  const selected = options.selectedProjectId == null
    ? undefined
    : projects.find((project) => project.id === options.selectedProjectId);
  if (selected && !visible.some((project) => project.id === selected.id)) {
    visible[visible.length - 1] = selected;
  }
  return {
    projects: visible,
    hiddenCount: projects.length - visible.length,
    compacted: true
  };
}

function scoreQuickOpenProject(project: ProjectSummary, query: string) {
  // Folded, not merely lowercased: the sidebar filter has always folded, so a
  // project named with accents used to pass the filter and then score zero here,
  // which drops it from quick open entirely.
  const normalizedQuery = foldSearchText(query);
  if (!normalizedQuery) return 0;
  const names = [
    project.name,
    project.antigravityName ?? "",
    folderName(project.path)
  ].filter(Boolean).map((value) => foldSearchText(value));
  const path = foldSearchText(project.path);
  const tokens = normalizedQuery.split(/\s+/).filter(Boolean);
  const haystack = [...names, path].join("\n");
  if (!tokens.every((token) => haystack.includes(token))) return 0;

  if (names.some((name) => name === normalizedQuery)) return 10_000;
  if (names.some((name) => name.startsWith(normalizedQuery))) return 9_000;
  if (names.some((name) => name.includes(normalizedQuery))) return 8_000;
  if (normalizedQuery.length >= 3 && path.includes(normalizedQuery)) return 6_000;
  return 7_000 + Math.min(tokens.length, 10) * 10;
}

function starterProjectRank(project: ProjectSummary) {
  let score = project.contextCount * 10;
  if (project.scanState === "scanned") score += 500;
  else if (project.scanState === "scanning") score += 250;
  if (project.isCurrent) score += 100;
  if (project.pinned) score += 100;
  return score;
}

function folderName(path: string) {
  const segments = path.split(/[\\/]/).filter(Boolean);
  return segments[segments.length - 1] ?? path;
}

function kindRank(kind: string) {
  return kind === "project" ? 0 : 1;
}
