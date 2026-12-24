import type { DocumentHit, SessionDiscoveryCandidate } from "./types";

export type ProjectCatalogScope = "current" | "all";
export type DocumentSearchScope = ProjectCatalogScope | "project";
export type DuplicateSearchScope = ProjectCatalogScope | "file";

export const DOCUMENT_SEARCH_DEFAULT_RESULTS = 20;
export const DOCUMENT_SEARCH_MAX_RESULTS = 500;
export const DOCUMENT_SEARCH_MAX_QUERY_CHARS = 256;
export const DOCUMENT_SEARCH_MAX_QUERY_TERMS = 16;
// Search inside files matches the stored text, headings, name and folder of each indexed
// project doc (hangar-db document_fts: path, title, headings, body), and nothing else.
export const DOCUMENT_SEARCH_MATCH_EXPLANATION =
  "Finds project docs whose text, name or folder has all of your words, in any order.";

export interface ProjectPickerCandidate {
  id: number;
  name: string;
  path: string;
  antigravityName?: string | null;
  /** "fixture" for an example project. */
  source?: string;
}

export type ProjectPickerResolution =
  | { kind: "empty"; project: null; matches: [] }
  | { kind: "none"; project: null; matches: [] }
  | { kind: "ambiguous"; project: null; matches: ProjectPickerCandidate[] }
  | { kind: "resolved"; project: ProjectPickerCandidate; matches: ProjectPickerCandidate[] };

interface DocumentSearchCriteria {
  query: string;
  scope: DocumentSearchScope;
  projectId: number | null;
  indexedKind: string;
  pathFilter: string;
  nameFilter: string;
  limit: number;
  includeFixtureProjects: boolean;
  /** How deep the search reads: "docs" (the default) adds nothing to the key. */
  level?: DocumentSearchLevel;
  includeGenerated?: boolean;
}

/** Docs (indexed) · + code (read live) · + AI conversations · everything, databases included. */
export type DocumentSearchLevel = "docs" | "code" | "conversations" | "everything";

/**
 * What to say when a search ended before it read every code file: few results may then mean
 * files not read, not files without these words. `null` when every code file was read, when
 * the list is full (it says so itself), and for Search everything, which reads them again.
 */
export function codeFilesNotReadNote({ truncated, shown, limit, level, oneProject, folder }: {
  truncated: boolean;
  shown: number;
  limit: number;
  level: DocumentSearchLevel;
  oneProject: boolean;
  /** The folder typed under More filters. */
  folder: string;
}): string | null {
  if (!truncated || shown >= limit || level === "everything") return null;
  if (oneProject && folder.trim()) return "Code Hangar didn't get to every code file. Choose a smaller folder under More filters.";
  return `Code Hangar didn't get to every code file. ${oneProject ? "Add" : "Search one project, or add"} a folder under More filters.`;
}

interface OrphanSearchCriteria {
  mode: "lost" | "assets";
  scope: ProjectCatalogScope;
  projectId: number | null;
  minPreset: string;
  customMiB: number;
  includePartial: boolean;
  stalePreset: string;
  signals: string[];
  keyword: string;
  assetKind: string;
  minConfidence: string;
  includeFixtureProjects: boolean;
}

interface DuplicateSearchCriteria {
  scope: DuplicateSearchScope;
  projectId: number | null;
  currentFileNodeId: number | null;
  minPreset: string;
  customMiB: number;
  fileKind: string;
  limit: number;
  includeFixtureProjects: boolean;
}

export function documentSearchCriteriaKey(criteria: DocumentSearchCriteria) {
  return JSON.stringify([
    "documents",
    normalizeSearchText(criteria.query),
    criteria.scope,
    criteria.scope === "current" || criteria.scope === "project" ? criteria.projectId : null,
    criteria.indexedKind,
    normalizeSearchText(criteria.pathFilter),
    normalizeSearchText(criteria.nameFilter),
    boundedDocumentSearchLimit(criteria.limit),
    criteria.includeFixtureProjects,
    // Only a deeper search adds this, so a docs-only key is unchanged.
    ...(criteria.level && criteria.level !== "docs" ? [criteria.level] : []),
    ...(criteria.level === "everything" && criteria.includeGenerated ? ["includeGenerated"] : [])
  ]);
}

export function boundedDocumentSearchLimit(limit?: number | null) {
  if (limit == null) return DOCUMENT_SEARCH_DEFAULT_RESULTS;
  if (!Number.isFinite(limit)) return DOCUMENT_SEARCH_MAX_RESULTS;
  const integer = Math.trunc(limit);
  if (integer === 0) return DOCUMENT_SEARCH_MAX_RESULTS;
  return Math.min(Math.max(integer, 1), DOCUMENT_SEARCH_MAX_RESULTS);
}

export function documentSearchQueryTerms(query: string) {
  return query
    .split(/\s+/u)
    .map((token) => token.replace(/[^\p{L}\p{N}_.-]+/gu, ""))
    .filter(Boolean);
}

export function documentSearchQueryError(query: string): string | null {
  const characterCount = query.length > DOCUMENT_SEARCH_MAX_QUERY_CHARS * 2
    ? DOCUMENT_SEARCH_MAX_QUERY_CHARS + 1
    : Array.from(query).length;
  if (characterCount > DOCUMENT_SEARCH_MAX_QUERY_CHARS) {
    return `Use at most ${DOCUMENT_SEARCH_MAX_QUERY_CHARS} characters in Words to find.`;
  }
  if (documentSearchQueryTerms(query).length > DOCUMENT_SEARCH_MAX_QUERY_TERMS) {
    return `Use at most ${DOCUMENT_SEARCH_MAX_QUERY_TERMS} words. Files must contain all of them.`;
  }
  return null;
}

export function prepareDocumentSearchFilters<T extends { query: string; limit?: number | null }>(
  filters: T
): T & { limit: number } {
  const queryError = documentSearchQueryError(filters.query);
  if (queryError) throw new RangeError(queryError);
  return {
    ...filters,
    limit: boundedDocumentSearchLimit(filters.limit)
  };
}

export function orphanSearchCriteriaKey(criteria: OrphanSearchCriteria) {
  const common = [
    "orphans",
    criteria.mode,
    criteria.scope,
    criteria.scope === "current" ? criteria.projectId : null,
    criteria.minPreset,
    criteria.minPreset === "custom" ? criteria.customMiB : null,
    criteria.includePartial,
    criteria.includeFixtureProjects
  ];
  return JSON.stringify(criteria.mode === "lost"
    ? [
        ...common,
        criteria.stalePreset,
        [...new Set(criteria.signals)].sort(),
        normalizeSearchText(criteria.keyword)
      ]
    : [...common, criteria.assetKind, criteria.minConfidence]);
}

export function duplicateSearchCriteriaKey(criteria: DuplicateSearchCriteria) {
  return JSON.stringify([
    "duplicates",
    criteria.scope,
    criteria.scope === "current" ? criteria.projectId : null,
    criteria.scope === "file" ? criteria.currentFileNodeId : null,
    criteria.minPreset,
    criteria.minPreset === "custom" ? criteria.customMiB : null,
    criteria.fileKind,
    criteria.limit,
    criteria.includeFixtureProjects
  ]);
}

export function retainRunningDuplicateConfirmations<T extends { loading: boolean }>(
  confirmations: Record<string, T>
): Record<string, T> {
  return Object.fromEntries(
    Object.entries(confirmations).filter(([, confirmation]) => confirmation.loading)
  );
}

export function scopeForDiscoveryEntry(
  currentScope: ProjectCatalogScope,
  selectedProjectId: number | null
): ProjectCatalogScope;
export function scopeForDiscoveryEntry(
  currentScope: DuplicateSearchScope,
  selectedProjectId: number | null
): DuplicateSearchScope;
export function scopeForDiscoveryEntry(
  currentScope: DuplicateSearchScope,
  selectedProjectId: number | null
): DuplicateSearchScope {
  if (currentScope === "current" && selectedProjectId == null) return "all";
  return currentScope;
}

export function scopeForDocumentSearchEntry(
  currentScope: DocumentSearchScope,
  selectedProjectId: number | null
): DocumentSearchScope {
  if (currentScope === "current" && selectedProjectId == null) return "all";
  return currentScope;
}

/**
 * Resolve a typed project value without silently choosing the wrong project.
 * Only an exact normalized name, alias, folder name or path resolves. Partial
 * matches are returned for guidance, but never silently become the search scope.
 */
export function resolveProjectPickerInput(
  projects: readonly ProjectPickerCandidate[],
  input: string
): ProjectPickerResolution {
  const normalizedInput = normalizeProjectPickerText(input);
  if (!normalizedInput) return { kind: "empty", project: null, matches: [] };
  const compactInput = normalizedInput.replaceAll(" ", "");

  const indexed = projects.map((project) => ({
    project,
    fields: projectPickerFields(project)
  }));
  const exact = indexed.filter(({ fields }) => fields.some((field) => (
    field.normalized === normalizedInput || field.compact === compactInput
  )));
  if (exact.length === 1) {
    return { kind: "resolved", project: exact[0].project, matches: [exact[0].project] };
  }
  if (exact.length > 1) {
    return { kind: "ambiguous", project: null, matches: stableProjectPickerOrder(exact.map(({ project }) => project)) };
  }

  const tokens = normalizedInput.split(" ").filter(Boolean);
  const fuzzy = indexed.filter(({ fields }) => tokens.every((token) =>
    fields.some((field) => field.words.some((word) => word.startsWith(token)))
  ));
  if (fuzzy.length > 0) {
    return { kind: "ambiguous", project: null, matches: stableProjectPickerOrder(fuzzy.map(({ project }) => project)) };
  }
  return { kind: "none", project: null, matches: [] };
}

/**
 * What a project suggestion puts in the project box: its folder for a real project,
 * "{name} (example)" for an example project, whose internal address (fixture://…) is
 * never shown. It resolves exactly in `resolveProjectPickerInput`, even when a project
 * of the person's own has the same name.
 */
export function projectPickerOptionValue(project: Pick<ProjectPickerCandidate, "name" | "path" | "source">): string {
  return project.source === "fixture" ? exampleProjectPickerValue(project.name) : project.path;
}

function exampleProjectPickerValue(name: string) {
  return `${name} (example)`;
}

export function projectPickerInputStatus(resolution: ProjectPickerResolution): string | null {
  switch (resolution.kind) {
    case "empty":
      return "Type a project's name or folder.";
    case "none":
      return "No project has this name or folder.";
    case "ambiguous":
      return resolution.matches.length === 1
        ? "One project is close. Type its exact name or folder, or pick it from the list."
        : `${resolution.matches.length} projects match. Type the exact name or folder.`;
    case "resolved":
      return null;
  }
}

function projectPickerFields(project: ProjectPickerCandidate) {
  // An example project also answers to "{name} (example)", the value its suggestion puts
  // in the box, so it stays pickable when a project of the person's own has its name.
  const exampleName = project.source === "fixture" ? exampleProjectPickerValue(project.name) : "";
  return [project.name, project.antigravityName ?? "", folderName(project.path), project.path, exampleName]
    .map((value) => normalizeProjectPickerText(value))
    .filter(Boolean)
    .map((normalized) => ({
      normalized,
      compact: normalized.replaceAll(" ", ""),
      words: normalized.split(" ").filter(Boolean)
    }));
}

function normalizeProjectPickerText(value: string) {
  return value
    .replace(/([\p{Ll}\d])(\p{Lu})/gu, "$1 $2")
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .toLocaleLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim()
    .replace(/\s+/g, " ");
}

function folderName(path: string) {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

function stableProjectPickerOrder(projects: ProjectPickerCandidate[]) {
  return projects.sort((left, right) => left.name.localeCompare(right.name) || left.path.localeCompare(right.path));
}

function normalizeSearchText(value: string) {
  return value.trim().toLocaleLowerCase();
}

/** The words a search looks for, as the deep search reads them: a phrase in double
 * quotes, or each word on its own, in any case. */
export function searchTerms(query: string): string[] {
  const trimmed = query.trim();
  if (trimmed.includes('"')) {
    const phrase = trimmed.replace(/"/g, "").trim().toLowerCase();
    return phrase ? [phrase] : [];
  }
  return trimmed.split(/\s+/).map((term) => term.toLowerCase()).filter(Boolean);
}

/** Whether `text` holds every one of `terms` (any case). */
export function textHasEvery(text: string, terms: string[]): boolean {
  if (terms.length === 0) return false;
  const lower = text.toLowerCase();
  return terms.every((term) => lower.includes(term));
}

/** How much of a conversation to load so it opens with its match: up to the match plus
 * a margin, in steps of 256 KB. */
export function sessionBytesForMatch(matchBytes: number): number {
  const step = 256 * 1024;
  return Math.ceil((Math.max(0, matchBytes) + step) / step) * step;
}

/** Above this, the part that holds the words is loaded with "Load everything" (which
 * streams the conversation) instead of as one window. */
export const SESSION_MATCH_WINDOW_MAX_BYTES = 32 * 1024 * 1024;

/**
 * A found conversation that opened on its NEWEST part (a .jsonl is read from its end):
 * how much more to load so the part holding the words is in. `matchBytes` counts from the
 * start of the file, the loaded part ends at the end of the file, so the part needed is
 * everything from the match to the end, plus a margin. Returns the size to ask for,
 * "full" when that is too much for one window, or null when nothing more is needed
 * (the words are already inside, or the conversation is read from its start).
 */
export function sessionReloadForMatch(
  preview: { sizeBytes: number; previewLimitBytes: number; truncated: boolean },
  partShown: "newest" | "first",
  matchBytes: number | null
): number | "full" | null {
  if (matchBytes == null || !preview.truncated || partShown !== "newest") return null;
  const step = 256 * 1024;
  // matchBytes is where the matching line ENDS. It is already loaded when the loaded part
  // reaches back past it with room for the line itself (a guess: lines are rarely over 64 KB;
  // if one is, the reader's own find says "Not in the part loaded yet" and offers the rest).
  const fromMatchToEnd = Math.max(0, preview.sizeBytes - matchBytes);
  if (fromMatchToEnd + 64 * 1024 <= preview.previewLimitBytes) return null;
  const needed = Math.min(preview.sizeBytes, Math.ceil((fromMatchToEnd + step) / step) * step);
  if (needed <= preview.previewLimitBytes) return null;
  return needed > SESSION_MATCH_WINDOW_MAX_BYTES ? "full" : needed;
}

/**
 * A conversation the search found that the sidebar doesn't list, as something the
 * conversation reader can open. The hit's `path` is the AI app's name ("Claude Code");
 * the reader asks the backend for the file, which checks again that it is a conversation
 * file Code Hangar may read.
 */
export function sessionFromSearchHit(hit: DocumentHit): SessionDiscoveryCandidate | null {
  if (hit.kind !== "conversation" || !hit.sessionPath) return null;
  return {
    path: hit.sessionPath,
    displayName: hit.title,
    sourceKind: hit.path,
    sourceLabel: hit.path,
    sessionKind: hit.path,
    confidence: "low",
    linkedProjectPaths: [],
    linkedRegisteredProjectIds: [],
    association: "loose_session",
    modifiedMs: null
  };
}
