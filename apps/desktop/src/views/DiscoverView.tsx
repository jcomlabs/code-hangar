import { useEffect, useMemo, useRef, useState, type Dispatch, type MouseEvent, type SetStateAction } from "react";
import { AlertTriangle, CheckCircle2, ChevronDown, ChevronRight, Copy, Database, File, FileCode2, FileText, FolderOpen, ListChecks, Loader2, MessageSquare, PlusCircle, Search } from "lucide-react";

import type { ContextMenuItem } from "../ContextMenu";
import { api } from "../api";
import { ConceptHelp } from "../BeginnerHelp";
import { conversationSourceLabel, displayAppText, sourceAppMetas } from "../app-meta";
import { markdownToPlainText } from "../markdown";
import { DOCUMENT_SEARCH_MAX_RESULTS, codeFilesNotReadNote, documentSearchQueryError, projectPickerInputStatus, projectPickerOptionValue, type DocumentSearchLevel, type DocumentSearchScope, type ProjectPickerResolution } from "../documentSearch";
import { formatScanBytes } from "../scanProgress";
import { candidateHasLinkedSession, discoveryBlocksAdd, isTechnicalDiscoveryCandidate, shouldShowProjectCandidate } from "../discoveryCandidates";
import { discoverySourceStatus, limitedPlacesNote } from "../discoveryPlacesNote";
import type {
  DeepSearchStatus,
  DocumentHit,
  DuplicateCandidates,
  DuplicateConfirmation,
  DuplicateConfirmProgress,
  DuplicateGroup,
  DiscoverySignal,
  FilePreview,
  LostProjectCandidates,
  OrphanCandidates,
  ProjectSummary,
  ProjectDiscoveryCandidate,
  ProjectDiscoveryReport,
  SessionDiscoveryCandidate
} from "../types";
import { SectionTitle, confidenceWord, displayLocalPath, formatBytes, formatTimestamp, textMentionsDependencyCache, type ConfidenceSubject } from "../ui";

interface LostPreset {
  name: string;
  stalePreset: string;
  signals: string[];
  keyword: string;
  minPreset: string;
  customMiB: number;
  includePartial: boolean;
}

type FileMenuTarget = { nodeId: number; projectId?: number | null; path: string; label: string; itemKind?: string };
type PlanTarget = { nodeId: number; label: string; kind: string };
type LostCandidate = LostProjectCandidates["candidates"][number];
type OrphanCandidate = OrphanCandidates["candidates"][number];

const DOCUMENT_SEARCH_DEFAULT_LIMIT = 10;

export function shouldShowLostPresetPicker(presets: readonly unknown[]) {
  return presets.length > 0;
}

export interface DuplicateConfirmUiState {
  loading: boolean;
  jobId?: string;
  label?: string;
  stopping?: boolean;
  stopError?: string;
  progress?: DuplicateConfirmProgress;
  result?: DuplicateConfirmation;
  error?: string;
}

export interface DocumentSearchRunOverrides {
  scope?: DocumentSearchScope;
  kind?: "context" | "markdown" | "all";
  clearAdvanced?: boolean;
}

export type DuplicateConfirmStateMap = Record<string, DuplicateConfirmUiState>;

/** A folder search's result, shown as a banner above its suggestions. */
export interface DiscoveryFolderSearch {
  folder: string;
  addedCount: number;
}

export interface DiscoveryConversationList {
  query: string;
  collapsedGroups: Record<string, boolean>;
}

// The one confidence scale (Sure · Very likely · Maybe · Can't tell) and its
// subjects live in ui.tsx: "finding" for suggestions, conversation links and
// Forgotten projects (3 or more reasons = Sure), "hint" for Files with no known
// links and possible duplicates (never Sure). Find projects, Forgotten projects,
// Files with no known links, Duplicate files and the Details pane all use it, so
// no two screens rate the same thing differently. Re-exported for callers and
// tests that import it from this view.
export { confidenceWord };
export type { ConfidenceSubject };

/** Sizes as Windows Explorer shows them; an unknown size is never shown as 0. */
export function discoverSizeLabel(value?: number | null) {
  return value == null || !Number.isFinite(value) ? "Size not known yet" : formatScanBytes(value);
}

function discoverSizeWithPartial(value: number | null | undefined, partial: boolean) {
  const label = discoverSizeLabel(value);
  return partial && value != null && Number.isFinite(value) ? `${label}+` : label;
}

const CANDIDATE_KIND_WORDS: Record<string, string> = {
  project: "Project",
  folder: "Folder",
  image: "Image",
  video: "Video",
  media: "Audio",
  model: "Model",
  data: "Data or archive"
};

export function searchMinPresetForMode(value: string, advancedMode: boolean, fallback: string, allowAnySize = false) {
  return !advancedMode && (value === "custom" || (value === "0" && !allowAnySize)) ? fallback : value;
}

export function hiddenDiscoveryCandidateCount(loadedCount: number, visibleCount: number) {
  return Math.max(0, loadedCount - visibleCount);
}

export function documentAdvancedFilterCount(pathFilter: string, nameFilter: string, limit: number) {
  return Number(Boolean(pathFilter.trim()))
    + Number(Boolean(nameFilter.trim()))
    + Number(limit !== DOCUMENT_SEARCH_DEFAULT_LIMIT);
}

function useElapsedSeconds(active: boolean) {
  const [seconds, setSeconds] = useState(0);
  useEffect(() => {
    if (!active) {
      setSeconds(0);
      return;
    }
    const startedAt = Date.now();
    const timer = window.setInterval(
      () => setSeconds(Math.max(1, Math.round((Date.now() - startedAt) / 1000))),
      1_000
    );
    return () => window.clearInterval(timer);
  }, [active]);
  return seconds;
}

// Each id is a backend signal (hangar-db lost_project_signals); only the words change.
const LOST_SIGNAL_OPTIONS = [
  { id: "no_recent_opens", label: "Not opened in Code Hangar", help: "Nothing here is in Code Hangar's recent files. Opening it in your editor doesn't count." },
  { id: "no_context", label: "No project docs", help: "No README, AGENTS.md, CLAUDE.md, docs or prompt files were found here." },
  { id: "git_absent", label: "Not in Git", help: "No Git repository was found for this project, so it may be a loose copy or an export." },
  { id: "name_markers", label: "Named old, draft or test", help: "The name or folder contains old, draft, test, unused or archive." },
  { id: "partial_inventory", label: "Not fully scanned", help: "The scan stopped early here, so its size is at least what's shown." },
  { id: "keyword_match", label: "Matches your word", help: "The name or folder contains the word you typed under Word in the name or folder." }
];

/** Plain reason chips for a forgotten-project result, built from its signal ids. */
export function lostCandidateReasons(signals: readonly string[]) {
  return signals.map((signal) => LOST_SIGNAL_OPTIONS.find((option) => option.id === signal)?.label ?? signal.replaceAll("_", " "));
}

// Two reasons don't show that a project was left alone: "keyword_match" only
// says it matches the word you typed, and "partial_inventory" only says the
// scan stopped early. hangar-db lost_project_confidence leaves them out too
// (LOST_SIGNALS_NOT_LEFT_ALONE there), so a row counts only the other reasons:
// 3 or more read Sure, 2 Very likely, 1 Maybe, none Can't tell (the backend
// sends Low for none). It never rates higher than the backend does.
const LOST_SIGNALS_NOT_LEFT_ALONE = new Set(["keyword_match", "partial_inventory"]);
const LOST_CONFIDENCE_LEVELS = ["", "Low", "Medium", "High"];

/** The confidence a Forgotten projects row shows, from the reasons that suggest it was left alone. */
export function lostCandidateConfidence(candidate: { signals: readonly string[]; confidence?: string | null }) {
  const leftAloneReasons = Math.min(3, candidate.signals.filter((signal) => !LOST_SIGNALS_NOT_LEFT_ALONE.has(signal)).length);
  const backend = (candidate.confidence ?? "").trim().toLowerCase();
  const backendLevel = Math.max(0, LOST_CONFIDENCE_LEVELS.findIndex((level) => level !== "" && level.toLowerCase() === backend));
  return LOST_CONFIDENCE_LEVELS[Math.min(leftAloneReasons, backendLevel)];
}

export function orphanCandidatePathLabel(path: string) {
  // An example project isn't a real folder: never show its internal address.
  if (path.startsWith("fixture://")) {
    const inside = path.replace(/^fixture:[/][/][^/]+[/]?/, "");
    return inside || "Example project, not a real folder";
  }
  const cleaned = displayLocalPath(path).trim().replace(/[\\/]+$/, "");
  if (!cleaned || cleaned === ".") return "The project folder itself";
  return cleaned;
}

/**
 * Facts for a Files with no known links row (a hint, so never Sure) or, with
 * "finding", a Forgotten projects row (3 or more reasons that suggest it was
 * left alone can be Sure; pass lostCandidateConfidence as its confidence).
 */
export function orphanCandidateFacts(candidate: {
  candidateKind?: string | null;
  projectName?: string | null;
  confidence: string;
  physicalBytes?: number | null;
  footprintPartial: boolean;
}, confidenceSubject: ConfidenceSubject = "hint") {
  const kind = candidate.candidateKind?.trim() ?? "";
  const owner = candidate.projectName
    ? `Project: ${candidate.projectName}`
    : CANDIDATE_KIND_WORDS[kind.toLowerCase()] ?? (kind || "File");
  return [
    owner,
    `How sure: ${confidenceWord(candidate.confidence, confidenceSubject)}`,
    discoverSizeWithPartial(candidate.physicalBytes, candidate.footprintPartial)
  ];
}

/** Why a file is listed under Files with no known links, in plain words. */
export function orphanAssetReason(confidence: string) {
  return confidence.trim().toLowerCase() === "medium"
    ? "No known links · its name or folder contains \"unused\" or \"orphan\""
    : "No known links";
}

/** Never let a short list read as complete: name the projects the search couldn't look at. */
export function orphanNotCheckedNotice(result: { projectsNotChecked?: number } | null) {
  const count = result?.projectsNotChecked ?? 0;
  if (count <= 0) return null;
  const projects = count === 1 ? "1 project wasn't" : `${count} projects weren't`;
  const their = count === 1 ? "its" : "their";
  return `${projects} checked: ${their} file links need working out again after a scan. A cleanup check on any project works them out once every scan has finished. Then run this search again.`;
}

export function orphanResultCountLabel(
  result: { candidates: unknown[]; total: number } | null,
  loading: boolean
) {
  if (loading) return "searching…";
  if (!result) return "not searched yet";
  const shown = result.candidates.length;
  return result.total > shown ? `Showing ${shown} of ${result.total}` : String(result.total);
}

export function groupLostCandidatesForDisplay(
  candidates: LostCandidate[],
  projects: Array<Pick<ProjectSummary, "id" | "name">>
) {
  const projectNameById = new Map(projects.map((project) => [project.id, project.name]));
  const projectCandidates: LostCandidate[] = [];
  const folderGroups = new Map<number, { projectId: number; projectName: string; candidates: LostCandidate[] }>();
  for (const candidate of candidates) {
    if (candidate.candidateKind === "project") {
      projectCandidates.push(candidate);
      continue;
    }
    const group = folderGroups.get(candidate.projectId) ?? {
      projectId: candidate.projectId,
      projectName: projectNameById.get(candidate.projectId) ?? `Project ${candidate.projectId}`,
      candidates: []
    };
    group.candidates.push(candidate);
    folderGroups.set(candidate.projectId, group);
  }
  return { projectCandidates, folderGroups: [...folderGroups.values()] };
}

// Backend signal kinds (hangar-discovery registered-root matching, plus the one
// App.tsx adds after an add) that only restate a row's state. The row already
// says it: "Added · Open", "Already covered" or the overlap line.
const ROW_STATE_SIGNAL_KINDS = new Set([
  "already_registered",
  "registered_project_id",
  "nested_registered_root",
  "contains_registered_root"
]);

export function projectCandidateSignalChips(signals: DiscoverySignal[], limit = 8) {
  const groups = new Map<string, {
    label: string;
    count: number;
    details: string[];
    confidences: string[];
  }>();
  for (const signal of signals) {
    if (ROW_STATE_SIGNAL_KINDS.has(signal.kind)) continue;
    const label = signal.label.trim() || signal.kind.replaceAll("_", " ");
    const key = label.toLocaleLowerCase();
    const group = groups.get(key) ?? { label, count: 0, details: [], confidences: [] };
    group.count += 1;
    const detail = signal.detail?.trim();
    if (detail && !group.details.includes(detail)) group.details.push(detail);
    if (signal.confidence && !group.confidences.includes(signal.confidence)) group.confidences.push(signal.confidence);
    groups.set(key, group);
  }
  const chips = Array.from(groups.entries()).map(([key, group]) => {
    const compactLabel = compactProjectSignalLabel(group.label);
    const visibleDetails = group.details.slice(0, 3);
    const detailCopy = visibleDetails.length
      ? ` Details: ${visibleDetails.join("; ")}${group.details.length > visibleDetails.length ? `; +${group.details.length - visibleDetails.length} more` : ""}.`
      : "";
    const countCopy = group.count > 1 ? ` ${group.count} matching reasons.` : "";
    const confidenceCopy = group.confidences.length ? ` How sure: ${group.confidences.map((value) => confidenceWord(value)).join(", ")}.` : "";
    return {
      key,
      label: group.count > 1 ? `${compactLabel} (${group.count})` : compactLabel,
      help: `${plainSignalSentence(group.label)}${countCopy}${detailCopy}${confidenceCopy}`.replace(/\s+/g, " ").trim()
    };
  });
  return {
    visible: chips.slice(0, limit),
    hiddenCount: Math.max(0, chips.length - limit)
  };
}

// The backend signal labels below are matched as keys (hangar-discovery); only
// the returned words are copy.
function compactProjectSignalLabel(label: string) {
  const normalized = label.toLocaleLowerCase();
  if (normalized === "ai session working directory") return "AI conversations";
  if (normalized === "recent local activity") return "Recent activity";
  if (normalized === "project markers found in a known local folder") return "Project files";
  if (normalized === "referenced by local session metadata"
    || normalized === "referenced by local hermes session metadata"
    || normalized === "referenced by local cursor transcript metadata") return "Mentioned in conversations";
  if (normalized === "deliberately opened in a local ai app") return "Opened in an AI app";
  if (normalized === "readme project context") return "README";
  if (normalized === "claude project context") return "CLAUDE.md";
  if (normalized === "agents.md agent context") return "AGENTS.md";
  if (normalized === "gemini/antigravity context") return "GEMINI.md";
  if (normalized === "local .git metadata") return "Git";
  const manifest = PROJECT_MANIFEST_FILES[normalized];
  if (manifest) return manifest;
  return label;
}

// Backend marker labels (hangar-discovery PROJECT_MARKERS) for the file that
// defines a code project, shown as the file's own name.
const PROJECT_MANIFEST_FILES: Record<string, string> = {
  "node project manifest": "package.json",
  "python project manifest": "pyproject.toml",
  "rust project manifest": "Cargo.toml",
  "go project manifest": "go.mod"
};

// Signal kinds that come from your AI apps (their project lists and saved
// conversations) rather than from the files inside the folder. The same kinds
// make a folder a deliberate project in hangar-discovery
// (candidate_is_deliberate_project), plus the conversation-activity signal.
const AI_APP_SIGNAL_KINDS = new Set([
  "app_project_registry",
  "session_path",
  "antigravity_conversation_path",
  "cursor_transcript_path",
  "sqlite_path",
  "session_recent_activity"
]);

/**
 * Where a suggestion came from, named from its real reasons: your AI apps,
 * the files in the folder, or both. Never claims an AI app link that the
 * search didn't find.
 */
export function candidateFoundFromText(
  candidate: Pick<ProjectDiscoveryCandidate, "signals">,
  hasLinkedSession = false
) {
  const reasons = candidate.signals.filter((signal) => !ROW_STATE_SIGNAL_KINDS.has(signal.kind));
  const fromAiApps = hasLinkedSession || reasons.some((signal) => AI_APP_SIGNAL_KINDS.has(signal.kind));
  const fromFolder = reasons.some((signal) => !AI_APP_SIGNAL_KINDS.has(signal.kind));
  if (fromAiApps && fromFolder) return "From your AI apps and the folder's files";
  if (fromAiApps) return "From your AI apps";
  if (fromFolder) return "From the folder's files only";
  return "Found during the search";
}

/**
 * The quick count a search makes before a folder is added: files and folders
 * together, two levels deep, skipping build and package folders such as dist
 * or node_modules (hangar-discovery estimate_dir). It says so, because the
 * folder itself can hold more.
 */
export function candidateQuickCountLabel(
  candidate: Pick<ProjectDiscoveryCandidate, "estimatedFiles" | "estimatedBytes" | "estimatePartial">
) {
  if (candidate.estimatedFiles == null) return "Quick count: not known yet";
  const items = candidate.estimatedFiles;
  const plus = candidate.estimatePartial ? "+" : "";
  const what = items === 1 ? "file or folder" : "files and folders";
  return `Quick count: ${items.toLocaleString()}${plus} ${what}, ${discoverSizeWithPartial(candidate.estimatedBytes, candidate.estimatePartial)}, not counting build or package folders`;
}

function plainSignalSentence(label: string) {
  const normalized = label.toLocaleLowerCase();
  if (normalized === "ai session working directory") return "An AI conversation worked in this folder.";
  if (normalized === "recent local activity") return "Files here changed recently.";
  if (normalized === "project markers found in a known local folder") return "It has project files, in a folder where projects usually live.";
  if (normalized === "referenced by local session metadata"
    || normalized === "referenced by local hermes session metadata"
    || normalized === "referenced by local cursor transcript metadata") return "An AI conversation mentions this folder.";
  if (normalized === "deliberately opened in a local ai app") return "It was opened in an AI app.";
  if (normalized === "readme project context") return "It has a README.";
  if (normalized === "claude project context") return "It has a CLAUDE.md file.";
  if (normalized === "agents.md agent context") return "It has an AGENTS.md file, which gives AI tools instructions for this project.";
  if (normalized === "gemini/antigravity context") return "It has a GEMINI.md file, which Gemini and Antigravity read.";
  if (normalized === "local .git metadata") return "It uses Git.";
  const manifest = PROJECT_MANIFEST_FILES[normalized];
  if (manifest) return `It has a ${manifest} file, which sets up a code project.`;
  return `${label}.`;
}

/**
 * Card order for Find projects: suggestions still waiting for a decision first,
 * added ones after. The order is decided once per set of results (when they
 * arrive, or again while a search is still running) and then kept, so pressing
 * Add to Code Hangar marks that card in place instead of moving it: the next
 * click lands on the card the person aimed at, not the one that slid under it.
 */
export function stableDiscoveryOrder(
  candidates: readonly ProjectDiscoveryCandidate[],
  previous: readonly string[] | null,
  stillSearching = false
): readonly string[] {
  if (!stillSearching && previous && previous.length === candidates.length) {
    const known = new Set(previous);
    if (candidates.every((candidate) => known.has(candidate.path))) return previous;
  }
  return [
    ...candidates.filter((candidate) => !candidate.alreadyRegistered),
    ...candidates.filter((candidate) => candidate.alreadyRegistered)
  ].map((candidate) => candidate.path);
}

export function DiscoverProjectDiscoveryView({
  loading,
  error,
  report,
  runProjectDiscovery,
  addCandidateAsRoot,
  addVisibleCandidatesAsRoots,
  onOpenSession,
  conversationListRef,
  folderSearch = null,
  recentlyAddedPaths,
  onSearchFolder,
  onOpenProject,
  onRowMenu,
  onCopyPath
}: {
  loading: boolean;
  error: string | null;
  report: ProjectDiscoveryReport | null;
  runProjectDiscovery: (limit?: number, kind?: "projects" | "sessions", includeTechnicalCandidates?: boolean) => void;
  addCandidateAsRoot: (candidate: ProjectDiscoveryCandidate) => void;
  addVisibleCandidatesAsRoots: (candidates: ProjectDiscoveryCandidate[]) => void;
  onOpenSession: (session: SessionDiscoveryCandidate) => void;
  conversationListRef?: { current: DiscoveryConversationList | null };
  /** Set right after Add projects › Search a folder or drive. */
  folderSearch?: DiscoveryFolderSearch | null;
  /** Folders added since Code Hangar opened; they stay listed as "Added" with Open. */
  recentlyAddedPaths?: ReadonlySet<string>;
  onSearchFolder?: () => void;
  onOpenProject?: (projectId: number) => void;
  /** Right-click on a found folder. */
  onRowMenu?: (event: MouseEvent<HTMLElement>, label: string, items: ContextMenuItem[]) => void;
  onCopyPath?: (path: string) => void;
}) {
  const [showTechnicalCandidates, setShowTechnicalCandidates] = useState(false);
  const [showLowerConfidence, setShowLowerConfidence] = useState(false);
  const [findMode, setFindMode] = useState<"projects" | "sessions">(() => conversationListRef?.current ? "sessions" : "projects");
  const [sessionQuery, setSessionQuery] = useState(() => conversationListRef?.current?.query ?? "");
  const [sessionGroupCollapsed, setSessionGroupCollapsed] = useState<Record<string, boolean>>(() => conversationListRef?.current?.collapsedGroups ?? {});
  useEffect(() => {
    if (!conversationListRef) return;
    const list = findMode === "sessions" ? { query: sessionQuery, collapsedGroups: sessionGroupCollapsed } : null;
    conversationListRef.current = list;
    return () => {
      // A fresh visit starts on Projects. Back/Forward supplies its own saved list.
      if (conversationListRef.current === list) conversationListRef.current = null;
    };
  }, [conversationListRef, findMode, sessionGroupCollapsed, sessionQuery]);
  const sessionLinkedPaths = useMemo(
    () => (report?.sessions ?? []).flatMap((session) => session.linkedProjectPaths),
    [report]
  );
  const candidateOrderRef = useRef<readonly string[] | null>(null);
  const visibleCandidates = useMemo(() => {
    const order = stableDiscoveryOrder(report?.candidates ?? [], candidateOrderRef.current, loading);
    candidateOrderRef.current = order;
    const position = new Map(order.map((path, index) => [path, index]));
    const shown = report?.candidates.filter((candidate) =>
      // A folder added since Code Hangar opened stays in view as "Added", so
      // the person sees where it went and can open it.
      (candidate.alreadyRegistered && Boolean(recentlyAddedPaths?.has(candidate.path)))
      || shouldShowProjectCandidate(
        candidate,
        showTechnicalCandidates,
        showLowerConfidence,
        candidateHasLinkedSession(candidate, sessionLinkedPaths)
      )
    ) ?? [];
    // Kept in the order the results arrived in (see stableDiscoveryOrder).
    return shown.sort((a, b) => (position.get(a.path) ?? 0) - (position.get(b.path) ?? 0));
  }, [report, loading, recentlyAddedPaths, showTechnicalCandidates, showLowerConfidence, sessionLinkedPaths]);
  const hiddenTechnicalCount = useMemo(
    () => report?.candidates.filter((candidate) => isTechnicalDiscoveryCandidate(candidate)).length ?? 0,
    [report]
  );
  const hiddenLowConfidenceCount = useMemo(
    () =>
      report?.candidates.filter(
        (candidate) =>
          !candidate.alreadyRegistered &&
          candidate.overlapKind === "none" &&
          !isTechnicalDiscoveryCandidate(candidate) &&
          !candidateHasLinkedSession(candidate, sessionLinkedPaths)
      ).length ?? 0,
    [report, sessionLinkedPaths]
  );
  const visibleSessions = useMemo(() => {
    const query = sessionQuery.trim().toLocaleLowerCase();
    const sessions = report?.sessions ?? [];
    if (!query) return sessions;
    return sessions.filter((session) => [
      session.displayName,
      session.path,
      conversationSourceLabel(session.sourceLabel),
      displayAppText(session.sessionKind),
      session.association,
      ...session.linkedProjectPaths
    ].some((value) => value.toLocaleLowerCase().includes(query)));
  }, [report, sessionQuery]);
  const sessionGroups = useMemo(() => {
    const map = new Map<string, SessionDiscoveryCandidate[]>();
    for (const session of visibleSessions) {
      const key = displayAppText(session.sessionKind || "Other");
      const bucket = map.get(key);
      if (bucket) bucket.push(session);
      else map.set(key, [session]);
    }
    // Apps first (most sessions first), high-volume agents (Hermes/NemoClaw) last.
    return [...map.entries()].sort((a, b) => {
      const ah = isHermesSessionGroup(a[0]) ? 1 : 0;
      const bh = isHermesSessionGroup(b[0]) ? 1 : 0;
      if (ah !== bh) return ah - bh;
      return b[1].length - a[1].length;
    });
  }, [visibleSessions]);
  const allSessionGroupCount = useMemo(
    () => new Set((report?.sessions ?? []).map((session) => displayAppText(session.sessionKind || "Other"))).size,
    [report]
  );
  const isSessionGroupCollapsed = (key: string, count: number) =>
    key in sessionGroupCollapsed ? sessionGroupCollapsed[key] : defaultSessionGroupCollapsed(key, count);
  const toggleSessionGroup = (key: string, count: number) =>
    setSessionGroupCollapsed((current) => ({ ...current, [key]: !isSessionGroupCollapsed(key, count) }));
  const addableCandidates = visibleCandidates.filter((candidate) => !discoveryBlocksAdd(candidate));
  const availableSourceCount = report?.searchedLocations.filter((source) => source.exists).length ?? 0;
  const limitedPlaces = limitedPlacesNote(report);
  const hiddenProjectCount = hiddenDiscoveryCandidateCount(report?.candidates.length ?? 0, visibleCandidates.length);
  const hiddenProjectSummary = hiddenDiscoveryCandidateSummary(report?.candidates ?? [], visibleCandidates);
  const addedCount = visibleCandidates.length - addableCandidates.length;
  // The folder-search banner describes one report: the one a folder search
  // returned (hangar-discovery tags it "deep_scan_root"). Once Find projects,
  // Find AI conversations or a refresh replaces the report, the banner goes.
  // App.tsx clears folderSearch when a new folder search starts, so a tagged
  // report can only pair with its own result.
  const folderSearchRoot = report?.searchedLocations.find((source) => source.sourceKind === "deep_scan_root") ?? null;
  const showFolderSearchBanner = Boolean(report && folderSearch && folderSearchRoot && findMode === "projects");

  return (
    <section className="pane-section">
      <div className="filter-panel discovery-run-panel" data-help="Looks at what your AI apps saved on this PC. Nothing is added until you choose, and nothing is sent anywhere.">
        {report ? <p className="discovery-section-head">Search again</p> : null}
        <div className="discovery-run-actions">
          <button className={`action-button ${findMode === "projects" ? "active" : ""}`} type="button" disabled={loading} onClick={() => { setFindMode("projects"); void runProjectDiscovery(500, "projects"); }} data-help="Looks across this PC for folders your AI tools worked in and lists the new ones. Nothing is added until you choose.">
            {loading && findMode === "projects" ? "Finding projects…" : "Find projects"}
          </button>
          <button className={`action-button ${findMode === "sessions" ? "active" : ""}`} type="button" disabled={loading} onClick={() => { setFindMode("sessions"); void runProjectDiscovery(500, "sessions"); }} data-help="Lists every conversation your AI apps saved on this PC, including agent chats and ones without a project. Also refreshes the sidebar list.">
            {loading && findMode === "sessions" ? "Finding AI conversations…" : "Find AI conversations"}
          </button>
        </div>
        {loading ? <DiscoveryProgress /> : <DiscoveryProgressSpace />}
      </div>
      {error ? <p className="scan-error">Couldn't finish the search: {error}</p> : null}
      {showFolderSearchBanner && folderSearch ? (
        <div className="discovery-folder-banner" role="status">
          <div className="discovery-folder-banner-copy">
            <strong>Results for {displayLocalPath(folderSearch.folder)}</strong>
            <span>
              {folderSearch.addedCount.toLocaleString()} added for you · {addableCandidates.length.toLocaleString()} suggestion{addableCandidates.length === 1 ? "" : "s"} to review. Only folders inside it are listed.
            </span>
          </div>
          <div className="discovery-folder-banner-actions">
            {onSearchFolder ? (
              <button type="button" className="secondary-button compact" disabled={loading} onClick={onSearchFolder} data-help="Pick another folder or drive to search. Projects you clearly worked on are added for you; you choose the rest.">
                Search another folder…
              </button>
            ) : null}
            <button type="button" className="secondary-button compact" disabled={loading} onClick={() => { setFindMode("projects"); void runProjectDiscovery(500, "projects"); }} data-help="Look across this whole PC instead of one folder. Nothing is added until you choose.">
              Search the whole PC
            </button>
          </div>
        </div>
      ) : null}
      {report ? (
        <>
          <div className="discovery-summary-grid" aria-label="Search summary">
            {findMode === "projects" ? (
              <>
                <DiscoveryMetric
                  label="New projects to review"
                  value={addableCandidates.length.toLocaleString()}
                  detail={hiddenProjectCount > 0 ? `${hiddenProjectCount.toLocaleString()} not shown` : "Nothing hidden"}
                  detailHelp={hiddenProjectSummary}
                />
                <DiscoveryMetric
                  label="Found in total"
                  value={report.totalCandidates.toLocaleString()}
                  detail={report.candidates.length < report.totalCandidates ? `Showing the first ${report.candidates.length.toLocaleString()}` : "Includes projects already in Code Hangar"}
                />
              </>
            ) : (
              <>
                <DiscoveryMetric
                  label="AI conversations"
                  value={`${visibleSessions.length.toLocaleString()} shown`}
                  detail={report.sessions.length < report.totalSessions ? `Showing the first ${report.sessions.length.toLocaleString()} of ${report.totalSessions.toLocaleString()}` : `${report.totalSessions.toLocaleString()} in total`}
                />
                <DiscoveryMetric
                  label="Apps"
                  value={`${sessionGroups.length.toLocaleString()} shown`}
                  detail={`${allSessionGroupCount.toLocaleString()} app${allSessionGroupCount === 1 ? "" : "s"} in total`}
                />
              </>
            )}
          </div>
          {limitedPlaces ? (
            <p className="preview-notice warning-tone" role="status">
              {limitedPlaces}
              {" "}An empty list doesn't prove there are none.
            </p>
          ) : null}
          {findMode === "projects" ? (
          <>
          {addableCandidates.length > 0 ? (
            <p className="discovery-summary-sentence">
              {addableCandidates.length.toLocaleString()} new project{addableCandidates.length === 1 ? "" : "s"} to review. Add the ones you recognise; your files don't change.
            </p>
          ) : addedCount > 0 && !(hiddenLowConfidenceCount > 0 && !showLowerConfidence) ? (
            <p className="discovery-summary-sentence">Everything left here is already added.</p>
          ) : null}
          <div className="discovery-results-head">
            <p className="discovery-section-head">Suggestions</p>
            <span className="relationship-count-pill">{addableCandidates.length}</span>
          </div>
          <div className="orphan-list discovery-candidate-list">
            {addableCandidates.length === 0 && hiddenLowConfidenceCount > 0 && !showLowerConfidence ? (
              // The only projects found have no AI conversation, so the
              // default filter hides them. Say so here and offer them directly
              // instead of sending people to Not seeing a project?. Rows already added stay
              // in the list as "Added", so "nothing addable in view" is the test, not an
              // empty list: a second search of the same folder would hide its new project
              // behind the added rows with no way to show it.
              <div className="empty-action-panel discovery-hidden-no-conversation" data-help="Folders no AI conversation worked in are hidden by default. Showing them adds nothing until you choose.">
                <div className="empty-action-copy">
                  <strong>{hiddenNoConversationTitle(hiddenLowConfidenceCount)}</strong>
                  <span>{hiddenNoConversationDetail(hiddenLowConfidenceCount, showFolderSearchBanner)}</span>
                </div>
                <div className="empty-action-buttons">
                  {/* Never disabled while a search runs: it only shows more of the list on screen, like
                      its checkbox under Not seeing a project?, and a disabled button left the first click
                      during a search (Find projects, or Find AI conversations in the sidebar) doing nothing. */}
                  <button type="button" className="primary-button compact" onClick={() => setShowLowerConfidence(true)} data-help="Lists the folders that look like projects but have no AI conversation yet, the same as Include folders with no AI conversation. Nothing is added until you choose.">
                    {showHiddenNoConversationLabel(hiddenLowConfidenceCount)}
                  </button>
                  {onSearchFolder ? (
                    <button type="button" className="secondary-button compact" disabled={loading} onClick={onSearchFolder} data-help="Pick another folder or drive to search. Projects you clearly worked on are added for you.">
                      {showFolderSearchBanner ? "Search another folder…" : "Search a folder or drive…"}
                    </button>
                  ) : null}
                </div>
              </div>
            ) : visibleCandidates.length === 0 ? (
              <div className="empty-action-panel" data-help="Some folders are hidden by default. The options under “Not seeing a project?” show them.">
                <div className="empty-action-copy">
                  <strong>No new projects to review.</strong>
                  <span>Missing one? Open “Not seeing a project?” below, or search a folder.</span>
                </div>
                {onSearchFolder ? (
                  <div className="empty-action-buttons">
                    <button type="button" className="secondary-button compact" disabled={loading} onClick={onSearchFolder} data-help="Pick one folder or drive to search. Projects you clearly worked on are added for you.">
                      Search a folder or drive…
                    </button>
                  </div>
                ) : null}
              </div>
            ) : null}
            {visibleCandidates.map((candidate) => {
              const added = candidate.alreadyRegistered;
              const existingProjectId = candidate.existingProjectId;
              const blocksAdd = discoveryBlocksAdd(candidate);
              const overlapText = discoveryOverlapText(candidate);
              const signalChips = projectCandidateSignalChips(candidate.signals);
              const providerMetas = sourceAppMetas(candidate.sourceKinds);
              const foundFrom = candidateFoundFromText(candidate, candidateHasLinkedSession(candidate, sessionLinkedPaths));
              return (
                <div
                  className={`orphan-row discovery-candidate ${added ? "registered" : ""}`}
                  key={candidate.path}
                  data-help={`How sure: ${confidenceWord(candidate.confidence)}. ${foundFrom}.${overlapText ? ` ${overlapText}` : ""}`}
                  onContextMenu={onRowMenu ? (event) => onRowMenu(event, candidate.displayName, [
                    ...(added && existingProjectId != null && onOpenProject
                      ? [{ id: "open-project", label: "Open project", section: "Open", icon: <FolderOpen size={15} />, help: `Open ${candidate.displayName}.`, onSelect: () => onOpenProject(existingProjectId) }]
                      : !added && !blocksAdd
                        ? [{ id: "add-project", label: "Add to Code Hangar", section: "Add", icon: <PlusCircle size={15} />, help: "Adds this folder to Code Hangar and scans it. Scanning only reads your files.", onSelect: () => void addCandidateAsRoot(candidate) }]
                        : []),
                    ...(onCopyPath ? [{ id: "copy-path", label: "Copy path", section: "Copy", icon: <Copy size={15} />, help: `Copy the folder path of ${candidate.displayName}.`, onSelect: () => onCopyPath(candidate.path) }] : [])
                  ]) : undefined}
                >
                  <div className="orphan-row-main static-row">
                    <strong>{candidate.displayName}</strong>
                    <span>{displayLocalPath(candidate.path)}</span>
                    <small>
                      {formatDiscoveryKind(candidate.projectKind)} · How sure: {confidenceWord(candidate.confidence)} · {foundFrom}
                    </small>
                    <small data-help="A quick look before adding: files and folders two levels deep, without build or package folders such as dist or node_modules. It isn't the folder's full size.">
                      {candidateQuickCountLabel(candidate)}
                    </small>
                    {!added && candidate.overlapKind !== "none" ? <small>{overlapText}</small> : null}
                    {!added && candidate.containsRegisteredRoots.length > 0 ? <small>Contains project folders you already added: {candidate.containsRegisteredRoots.join("; ")}</small> : null}
                    <div className="signal-chip-list">
                      {providerMetas.map((meta) => (
                        <span
                          className={`app-badge app-badge--${meta.slug}`}
                          key={`${candidate.path}-provider-${meta.slug}`}
                          title={`Found through ${meta.label}`}
                        >
                          {meta.label}
                        </span>
                      ))}
                      {signalChips.visible.map((signal) => (
                        <span className="signal-chip" key={`${candidate.path}-${signal.key}`} data-help={signal.help}>
                          {signal.label}
                        </span>
                      ))}
                      {signalChips.hiddenCount > 0 ? <span className="signal-chip">+{signalChips.hiddenCount} more</span> : null}
                    </div>
                  </div>
                  {added ? (
                    existingProjectId != null && onOpenProject ? (
                      <button
                        className="orphan-row-plan discovery-added"
                        type="button"
                        aria-label={`Added · Open ${candidate.displayName}`}
                        data-help={`${candidate.displayName} is in Code Hangar now. Open it to see its files and project docs.`}
                        onClick={() => onOpenProject(existingProjectId)}
                      >
                        <CheckCircle2 size={14} aria-hidden="true" />
                        Added · Open
                      </button>
                    ) : (
                      <span className="signal-chip discovery-added" data-help={`${candidate.displayName} is in Code Hangar now and is being scanned.`}>
                        <CheckCircle2 size={13} /> Added
                      </span>
                    )
                  ) : (
                    <button
                      className="orphan-row-plan"
                      type="button"
                      disabled={blocksAdd}
                      aria-label={`${blocksAdd ? "Already covered" : "Add to Code Hangar"}: ${candidate.displayName}`}
                      data-help={blocksAdd ? `${overlapText} Adding it again would count the same files twice.` : "Adds this folder to Code Hangar and scans it. Scanning only reads your files."}
                      onClick={() => void addCandidateAsRoot(candidate)}
                    >
                      <PlusCircle size={14} aria-hidden="true" />
                      {blocksAdd ? "Already covered" : "Add to Code Hangar"}
                    </button>
                  )}
                </div>
              );
            })}
          </div>
          {addableCandidates.length > 1 ? (
            <div className="discovery-bulk-actions">
              <button
                className="action-button"
                type="button"
                disabled={loading}
                onClick={() => void addVisibleCandidatesAsRoots(addableCandidates)}
                data-help={`Adds the ${addableCandidates.length} suggestions shown above to Code Hangar and scans them. Your files don't change.`}
              >
                <PlusCircle size={14} />
                Add all {addableCandidates.length.toLocaleString()}
              </button>
              <span className="muted">Each one is scanned right after; your files don't change.</span>
            </div>
          ) : null}
          <details className="advanced-filter-details discovery-more-options">
            <summary data-help="Show folders that are hidden by default, and the places Code Hangar looked.">Not seeing a project?</summary>
            <label className="toggle-row" data-help="By default only folders an AI conversation worked in are listed. Turn this on to also list folders that look like projects but have no AI conversation yet.">
              <input
                type="checkbox"
                checked={showLowerConfidence}
                onChange={(event) => setShowLowerConfidence(event.target.checked)}
              />
              Include folders with no AI conversation{hiddenLowConfidenceCount > 0 && !showLowerConfidence ? ` (${hiddenLowConfidenceCount} hidden)` : ""}
            </label>
            <label className="toggle-row" data-help="Also list folders that belong to your AI tools or to Windows, such as skills, model folders and package folders. They're never added automatically.">
              <input
                type="checkbox"
                checked={showTechnicalCandidates}
                onChange={(event) => {
                  const checked = event.target.checked;
                  setShowTechnicalCandidates(checked);
                  if (checked && hiddenTechnicalCount === 0) {
                    void runProjectDiscovery(500, "projects", true);
                  }
                }}
              />
              Include tool and system folders
            </label>
            <p className="muted filter-note">
              Folders already added, or inside one, aren't listed again. To look in one folder, use Add projects › Search a folder or drive.
            </p>
            <details className="advanced-filter-details">
              <summary data-help="The folders and AI app stores Code Hangar looked at during this search.">Places checked ({availableSourceCount} of {report.searchedLocations.length} found)</summary>
              <div className="source-list">
                {report.searchedLocations.map((source) => (
                  <div className={`source-row ${source.exists ? "available" : "missing"}`} key={`${source.sourceKind}-${source.path}`} data-help={source.detail ?? `Checked ${conversationSourceLabel(source.sourceLabel)}.`}>
                    <strong>{conversationSourceLabel(source.sourceLabel)}</strong>
                    <span>{discoverySourceStatus(source)}</span>
                    <small>{displayLocalPath(source.path)}</small>
                  </div>
                ))}
              </div>
            </details>
          </details>
          </>
          ) : null}
          {findMode === "sessions" ? (
          <div className="discovery-session-section">
            <SectionTitle icon={<Search size={15} />} label="AI conversations" trailing={<ConceptHelp concept="sessions" />} />
            <p className="muted help-copy">
              Conversations your AI apps saved on this PC. Opening one only reads it.
            </p>
            <div className="discovery-manage-card" data-help="Filter the conversations below. This only searches the list on this page.">
              <p className="discovery-section-head">Filter conversations</p>
              <label className="field-label" data-help="Filter by title, app, folder or project. This only searches the list below, not inside the conversations.">
                Find a conversation
                <input
                  type="search"
                  value={sessionQuery}
                  onChange={(event) => setSessionQuery(event.target.value)}
                  placeholder="ChatGPT, Claude, project folder…"
                />
              </label>
            </div>
            <div className="discovery-results-head">
              <p className="discovery-section-head">AI conversations by app</p>
              <span className="relationship-count-pill">{visibleSessions.length}</span>
            </div>
            <div className="orphan-list discovery-candidate-list">
              {visibleSessions.length === 0 ? (
                <div className="empty-action-panel" data-help={sessionQuery.trim() ? "Nothing in this list matches your search. Clear it to see every app again." : "Some apps store conversations where Code Hangar can't read them, so the list may be incomplete."}>
                  <strong>{sessionQuery.trim() ? "No conversations match this search." : "No AI conversations found. Some may be missing if an app stores them where Code Hangar can't read."}</strong>
                  {sessionQuery.trim() ? (
                    <button className="action-button" type="button" onClick={() => setSessionQuery("")} data-help="Clear the search and show every conversation again.">Clear search</button>
                  ) : (
                    <button className="action-button" type="button" disabled={loading} onClick={() => void runProjectDiscovery(500, "sessions")} data-help="Look again for conversations your AI apps saved on this PC. Nothing is sent anywhere.">Find AI conversations</button>
                  )}
                </div>
              ) : null}
              {sessionGroups.map(([groupKey, groupSessions]) => {
                const collapsed = isSessionGroupCollapsed(groupKey, groupSessions.length);
                return (
                  <div className="session-group" key={groupKey}>
                    <button
                      type="button"
                      className="session-group-header"
                      aria-expanded={!collapsed}
                      onClick={() => toggleSessionGroup(groupKey, groupSessions.length)}
                      data-help={`${groupSessions.length} ${groupKey} conversation${groupSessions.length === 1 ? "" : "s"}. Click to ${collapsed ? "show" : "hide"} them.${defaultSessionGroupCollapsed(groupKey, groupSessions.length) ? " Big groups and agent chats start collapsed to keep the list short." : ""}`}
                    >
                      {collapsed ? <ChevronRight size={14} /> : <ChevronDown size={14} />}
                      <span>{groupKey}</span>
                      <small>{groupSessions.length}</small>
                    </button>
                    {!collapsed
                      ? groupSessions.map((session) => {
                          const sessionFacts = discoverSessionFacts(session);
                          return (
                           <button
                             type="button"
                             className="orphan-row discovery-candidate session-candidate session-candidate-button"
                             key={`${session.sourceKind}-${session.path}`}
                             onClick={() => onOpenSession(session)}
                             data-help={discoverSessionHelp(session)}
                           >
                             <div className="orphan-row-main static-row">
                               <div className="session-card-title">
                                 <strong>{session.displayName}</strong>
                                 <span>{conversationSourceLabel(session.sourceLabel)}</span>
                              </div>
                               <div className="session-card-meta">
                                 <span>{displayAppText(session.sessionKind)}</span>
                                 <span>Project link: {confidenceWord(session.confidence)}</span>
                                 {session.modifiedMs != null ? <span>{formatTimestamp(session.modifiedMs)}</span> : null}
                               </div>
                               <div className="session-card-facts" aria-label="Linked folders">
                                 {sessionFacts.map((fact) => <small key={fact}>{fact}</small>)}
                               </div>
                             </div>
                           </button>
                          );
                        })
                       : null}
                  </div>
                );
              })}
            </div>
          </div>
          ) : null}
        </>
      ) : (
        <p className="muted result-empty">Nothing is added until you choose.</p>
      )}
    </section>
  );
}

function DiscoveryMetric({ label, value, detail, detailHelp = null }: { label: string; value: string; detail: string; detailHelp?: string | null }) {
  return (
    <div className="discovery-metric">
      <span>{label}</span>
      <strong>{value}</strong>
      {/* Why some are not shown lives in the hover help, not a second line. */}
      <small data-help={detailHelp ?? undefined}>{detail}</small>
    </div>
  );
}

export function DiscoveryProgress() {
  const [seconds, setSeconds] = useState(0);
  // Search a folder or drive reports the place it is checking (Find projects
  // leaves it empty), so a long search says what it is doing, not just "…".
  const [step, setStep] = useState<string | null>(null);
  useEffect(() => {
    const start = Date.now();
    let live = true;
    const id = setInterval(() => {
      setSeconds(Math.max(0, Math.round((Date.now() - start) / 1000)));
      api.projectDiscoveryStep().then((next) => { if (live) setStep(next); }, () => undefined);
    }, 1_000);
    return () => { live = false; clearInterval(id); };
  }, []);
  // One line, cut short with "…" when the step is long (the whole of it is in the
  // title): a second line made the row taller than the empty row that keeps its place.
  const copy = step ? `${step}… ${seconds}s` : `Looking for projects and AI conversations… ${seconds}s`;
  return (
    <div
      className="discovery-progress"
      role="status"
      aria-live="polite"
      data-help="Looking through what your AI apps saved. Nothing changes and nothing is sent anywhere. It usually takes a few seconds."
    >
      <div className="discovery-progress-track" aria-hidden="true"><span /></div>
      <span className="discovery-progress-copy" title={copy}>{copy}</span>
    </div>
  );
}

/**
 * Keeps the progress row's place while no search runs: the same row, empty and
 * invisible. Adding and removing the row moved everything below it by its
 * height, so a click aimed at Show hidden projects during a search landed on
 * the line under it once the search ended.
 */
export function DiscoveryProgressSpace() {
  return (
    <div className="discovery-progress discovery-progress-space" aria-hidden="true">
      <div className="discovery-progress-track" />
      <span className="discovery-progress-copy">&nbsp;</span>
    </div>
  );
}

/**
 * Explains the suggestions that are not on screen, so an empty or short list
 * never reads as "nothing else was found".
 */
export function hiddenDiscoveryCandidateSummary(
  candidates: readonly ProjectDiscoveryCandidate[],
  visible: readonly ProjectDiscoveryCandidate[]
): string | null {
  const shown = new Set(visible);
  let inCodeHangar = 0;
  let insideAdded = 0;
  let toolFolders = 0;
  let withoutConversation = 0;
  for (const candidate of candidates) {
    if (shown.has(candidate)) continue;
    if (candidate.alreadyRegistered) inCodeHangar += 1;
    else if (candidate.overlapKind !== "none") insideAdded += 1;
    else if (isTechnicalDiscoveryCandidate(candidate)) toolFolders += 1;
    else withoutConversation += 1;
  }
  const parts = [
    inCodeHangar > 0 ? `${inCodeHangar.toLocaleString()} already in Code Hangar` : null,
    insideAdded > 0 ? `${insideAdded.toLocaleString()} inside, or containing, a project folder you added` : null,
    toolFolders > 0 ? `${toolFolders.toLocaleString()} tool or system folder${toolFolders === 1 ? "" : "s"}` : null,
    withoutConversation > 0 ? `${withoutConversation.toLocaleString()} folder${withoutConversation === 1 ? "" : "s"} with no AI conversation` : null
  ].filter((part): part is string => part != null);
  return parts.length > 0 ? `Not shown: ${parts.join(", ")}.` : null;
}

/** Empty list, but the search found projects that have no AI conversation yet. */
export function hiddenNoConversationTitle(count: number) {
  return count === 1
    ? "1 project found, hidden because it has no AI conversation yet."
    : `${count.toLocaleString()} projects found, hidden because they have no AI conversation yet.`;
}

export function hiddenNoConversationDetail(count: number, folderSearch: boolean) {
  const them = count === 1 ? "it" : "them";
  return folderSearch
    ? `You searched this folder, so you can show ${them} and add what you want. Nothing is added until you choose.`
    : `Code Hangar lists only folders an AI conversation worked in unless you ask. Show ${them} to choose what to add.`;
}

export function showHiddenNoConversationLabel(count: number) {
  return count === 1 ? "Show 1 hidden project" : `Show ${count.toLocaleString()} hidden projects`;
}

// Agent chats (Hermes, NemoClaw, OpenClaw) are high-volume: listed last and
// collapsed by default. Matches App.tsx isHermesSessionKind.
function isHermesSessionGroup(kind: string) {
  const lower = kind.toLocaleLowerCase();
  return lower.includes("hermes") || lower.includes("nemoclaw") || lower.includes("openclaw");
}

export function defaultSessionGroupCollapsed(kind: string, count: number) {
  return isHermesSessionGroup(kind) || count > 8;
}

function sessionAssociationHelp(association: string) {
  if (association === "registered_project") return "It worked in a folder that belongs to a project you added.";
  if (association === "unregistered_project_reference") return "It mentions a folder you haven't added. Add that folder to see it as a project.";
  if (association === "loose_session") return "No project folder could be linked to it.";
  return "It was saved on this PC.";
}

export function discoverSessionFacts(session: SessionDiscoveryCandidate): string[] {
  if (!session.linkedProjectPaths.length) return ["No project folder"];
  const labels = session.linkedProjectPaths.map(compactLocalPathLabel);
  if (labels.length === 1) return [`Project: ${labels[0]}`];
  const visible = labels.slice(0, 2).join(", ");
  return [`Projects: ${visible}${labels.length > 2 ? ` +${labels.length - 2}` : ""}`];
}

export function discoverSessionHelp(session: SessionDiscoveryCandidate): string {
  const linkedPaths = session.linkedProjectPaths.length
    ? ` Linked folders: ${session.linkedProjectPaths.map(displayLocalPath).join("; ")}.`
    : " No linked project folder.";
  return `${displayAppText(session.sessionKind)} conversation from ${conversationSourceLabel(session.sourceLabel)}. ${sessionAssociationHelp(session.association)} Saved at: ${displayLocalPath(session.path)}.${linkedPaths} Opening it only reads it, and secrets are hidden.`;
}

function compactLocalPathLabel(path: string) {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts.at(-1) ?? path;
}

function formatDiscoveryKind(kind: string) {
  if (kind === "ai_assisted_project") return "AI project";
  if (kind === "code_project") return "Code project";
  if (kind === "technical_candidate") return "Tool or system folder";
  if (kind === "documentation_project") return "Docs project";
  return "Possible project";
}

function discoveryOverlapText(candidate: ProjectDiscoveryCandidate) {
  if (candidate.alreadyRegistered) return "Already in Code Hangar.";
  if (candidate.overlapKind === "inside_registered_root") return `It's inside ${candidate.nestedUnderRegistered ?? "a project folder"}, which you already added.`;
  if (candidate.overlapKind === "contains_registered_root") return "It contains a project folder you already added.";
  if (candidate.overlapKind === "mixed_overlap") return "It overlaps several project folders you already added.";
  return "";
}

export function DiscoverSearchView({
  documentQuery,
  setDocumentQuery,
  documentScope,
  setDocumentScope,
  documentProjectInput,
  setDocumentProjectInput,
  documentProjectResolution,
  documentKind,
  setDocumentKind,
  documentPathFilter,
  setDocumentPathFilter,
  documentNameFilter,
  setDocumentNameFilter,
  documentLimit,
  setDocumentLimit,
  documentSearching,
  runDocumentSearch,
  documentSearchRan,
  documentHits,
  documentSearchTruncated,
  documentSearchError,
  searchLevel = "docs",
  setSearchLevel,
  includeCodeByDefault = false,
  deepSearching = false,
  deepSearchStatus = null,
  deepSearchNote = null,
  includeGenerated = false,
  setIncludeGenerated,
  stopDeepSearch,
  openDeepHit,
  codeSearching = false,
  codeSearchTruncated = false,
  codeSearchNote = null,
  stopCodeSearch,
  projects,
  openDocumentHit,
  showFileMenu,
  selectedProjectId,
  showReview,
  openProject
}: {
  documentQuery: string;
  setDocumentQuery: (value: string) => void;
  documentScope: DocumentSearchScope;
  setDocumentScope: (value: DocumentSearchScope) => void;
  documentProjectInput: string;
  setDocumentProjectInput: (value: string) => void;
  documentProjectResolution: ProjectPickerResolution;
  documentKind: "context" | "markdown" | "all";
  setDocumentKind: (value: "context" | "markdown" | "all") => void;
  documentPathFilter: string;
  setDocumentPathFilter: (value: string) => void;
  documentNameFilter: string;
  setDocumentNameFilter: (value: string) => void;
  documentLimit: number;
  setDocumentLimit: (value: number) => void;
  documentSearching: boolean;
  runDocumentSearch: (overrides?: DocumentSearchRunOverrides) => void;
  documentSearchRan: boolean;
  documentHits: DocumentHit[];
  documentSearchTruncated: boolean;
  /** Kept for callers; the result line no longer shows it (a search time means nothing to the reader). */
  documentSearchDuration?: number | null;
  documentSearchError: string | null;
  /** How deep the search reads (Settings › Search inside files sets whether code is in by default). */
  searchLevel?: DocumentSearchLevel;
  setSearchLevel?: (value: DocumentSearchLevel) => void;
  includeCodeByDefault?: boolean;
  /** Search everything: also read generated folders (installed libraries, build output, caches). */
  includeGenerated?: boolean;
  setIncludeGenerated?: (value: boolean) => void;
  deepSearching?: boolean;
  deepSearchStatus?: DeepSearchStatus | null;
  deepSearchNote?: string | null;
  stopDeepSearch?: () => void;
  openDeepHit?: (hit: DocumentHit) => void;
  codeSearching?: boolean;
  codeSearchTruncated?: boolean;
  codeSearchNote?: string | null;
  stopCodeSearch?: () => void;
  projects: ProjectSummary[];
  openDocumentHit: (nodeId: number, projectId: number) => void;
  showFileMenu: (target: FileMenuTarget, event: MouseEvent<HTMLElement>) => void;
  selectedProjectId: number | null;
  showReview: () => void;
  openProject?: (projectId: number) => void;
}) {
  const projectNameById = useMemo(() => new Map(projects.map((project) => [project.id, project.name])), [projects]);
  const currentProjectLabel = currentProjectScopeLabel(projects, selectedProjectId);
  const markdownOnly = documentKind === "markdown";
  const currentScopeNeedsProject = !canRunDocumentSearch(documentScope, selectedProjectId, projects);
  const typedProjectNeedsResolution = documentScope === "project" && documentProjectResolution.kind !== "resolved";
  const scopeNeedsProject = currentScopeNeedsProject || typedProjectNeedsResolution;
  const queryError = documentSearchQueryError(documentQuery);
  const projectPickerStatus = documentScope === "project" ? projectPickerInputStatus(documentProjectResolution) : null;
  const safeManageProject = documentSafeManageProject(
    documentScope,
    selectedProjectId,
    documentProjectResolution.kind === "resolved" ? documentProjectResolution.project.id : null,
    projects
  );
  const showDocumentResults = documentSearchRan && !scopeNeedsProject;
  const searchEnabled = canSubmitDocumentSearch(documentQuery, documentSearching, scopeNeedsProject, queryError);
  const advancedFilterCount = documentAdvancedFilterCount(documentPathFilter, documentNameFilter, documentLimit);
  const [advancedFiltersOpen, setAdvancedFiltersOpen] = useState(advancedFilterCount > 0);
  // The docs-only notice opens the Include code choice when clicked.
  const [codeChoiceOpen, setCodeChoiceOpen] = useState(searchLevel !== "docs" || includeCodeByDefault);
  const includeCode = searchLevel !== "docs";
  const codeHits = documentHits.filter((hit) => hit.kind === "code").length;
  const deepHits = documentHits.filter((hit) => hit.kind === "conversation" || hit.kind === "file" || hit.kind === "database").length;
  const docHits = documentHits.length - codeHits - deepHits;
  const stillReading = codeSearching || deepSearching;
  const codeNotRead = codeFilesNotReadNote({
    truncated: codeSearchTruncated && !codeSearching, shown: documentHits.length, limit: documentLimit, level: searchLevel, oneProject: documentScope !== "all", folder: documentPathFilter
  });
  useEffect(() => {
    if (advancedFilterCount > 0) setAdvancedFiltersOpen(true);
  }, [advancedFilterCount]);
  return (
    <section className="pane-section">
      <form className="filter-panel" aria-busy={documentSearching} data-help="Searches the text, names and folders of your project docs, only when you press Search, and code files too when What to search includes code. Private or protected files are never searched." onSubmit={(event) => {
        event.preventDefault();
        if (searchEnabled) void runDocumentSearch();
      }}>
        <input autoFocus className="search-input" type="search" value={documentQuery} onChange={(event) => setDocumentQuery(event.target.value)} placeholder="Words to find…" aria-label="Words to find" data-help="Type the words to look for in your project docs, and in code files when What to search includes code. Private or protected files, and files not scanned yet, aren't searched." />
        <div className="filter-grid">
          <label data-help="Search the project selected in the sidebar, pick another project by name, or search all your projects.">
            Where to search
            <select value={documentScope} onChange={(event) => setDocumentScope(event.target.value as DocumentSearchScope)}>
              <option value="current">{currentProjectLabel}</option>
              <option value="project">Another project (type its name)…</option>
              <option value="all">All projects</option>
            </select>
          </label>
          {documentScope === "project" ? (
            <label className="document-project-picker" data-help="Type the project's exact name or folder, or pick it from the list. This box doesn't search inside files.">
              Project name or path
              <input
                type="search"
                list="document-search-projects"
                value={documentProjectInput}
                onChange={(event) => setDocumentProjectInput(event.target.value)}
                placeholder="Type a project name…"
                aria-describedby="document-project-picker-status"
                aria-invalid={documentProjectResolution.kind === "none" || documentProjectResolution.kind === "ambiguous"}
              />
              <datalist id="document-search-projects">
                {projects.map((project) => (
                  <option
                    key={project.id}
                    // An example project's address (fixture://…) is internal: its name goes
                    // in the box instead, and an exact name resolves (resolveProjectPickerInput).
                    value={projectPickerOptionValue(project)}
                    label={`${project.name}: ${displayLocalPath(project.path)}`}
                  />
                ))}
              </datalist>
            </label>
          ) : null}
          <label data-help="Project docs are the files that explain a project: README, AGENTS.md, CLAUDE.md, docs, prompts and rules. Code files are searched too only when What to search includes code.">
            Which files
            {/* Older searches saved "all" for the project docs option. */}
            <select value={documentKind === "all" ? "context" : documentKind} onChange={(event) => setDocumentKind(event.target.value as "context" | "markdown")}>
              <option value="context">Project docs (README, AGENTS…)</option>
              <option value="markdown">All Markdown files (.md)</option>
            </select>
          </label>
        </div>
        <details
          className="advanced-filter-details"
          open={advancedFiltersOpen}
          onToggle={(event) => setAdvancedFiltersOpen(event.currentTarget.open)}
        >
          <summary data-help="Narrow results by folder or file name, or change how many results to show.">
            More filters
            {advancedFilterCount > 0 ? (
              <>
                {" "}
                <span className="signal-chip" aria-label={`${advancedFilterCount} more filter${advancedFilterCount === 1 ? "" : "s"} active`}>
                  {advancedFilterCount} active
                </span>
              </>
            ) : null}
          </summary>
          <div className="filter-grid">
            <label data-help="Only show files whose path contains this text, such as docs, prompts or package.">
              Path contains
              <input type="text" value={documentPathFilter} onChange={(event) => setDocumentPathFilter(event.target.value)} placeholder="optional, e.g. docs" />
            </label>
            <label data-help="Only show files whose name or title contains this text, such as README or AGENTS.">
              Name contains
              <input type="text" value={documentNameFilter} onChange={(event) => setDocumentNameFilter(event.target.value)} placeholder="optional, e.g. README" />
            </label>
            <label data-help={`How many results to show. Code Hangar always stops at ${DOCUMENT_SEARCH_MAX_RESULTS}.`}>
              Show at most
              <select value={documentLimit} onChange={(event) => setDocumentLimit(Number(event.target.value))}>
                <option value={10}>10</option>
                <option value={25}>25</option>
                <option value={50}>50</option>
                <option value={100}>100</option>
                <option value={DOCUMENT_SEARCH_MAX_RESULTS}>{DOCUMENT_SEARCH_MAX_RESULTS} (maximum)</option>
              </select>
            </label>
          </div>
        </details>
        {currentScopeNeedsProject ? <p className="warning-inline">Pick a project in the sidebar, or set Where to search to All projects.</p> : null}
        {documentScope === "project" ? (
          <p id="document-project-picker-status" className={typedProjectNeedsResolution ? "warning-inline" : "muted filter-note"} role={typedProjectNeedsResolution ? "status" : undefined}>
            {documentProjectResolution.kind === "resolved"
              ? `Searching only ${documentProjectResolution.project.name} · ${displayLocalPath(documentProjectResolution.project.path)}.`
              : projectPickerStatus}
          </p>
        ) : null}
        {setSearchLevel ? (
          codeChoiceOpen ? (
            <fieldset className="search-level-choice" data-help="How deep Search inside files reads. Project docs are searched in an instant; everything else is read when you press Search. Private and protected files are never read.">
              <legend>What to search</legend>
              {SEARCH_LEVELS.map((level) => (
                <label key={level.value} className={`toggle-row search-level-${level.value}`}>
                  <input type="radio" name="search-level" checked={searchLevel === level.value} onChange={() => setSearchLevel(level.value)} />
                  <span><strong>{level.label}</strong><small>{level.detail}</small></span>
                </label>
              ))}
              {searchLevel === "everything" ? (
                <p className="search-level-warning" role="note">
                  <AlertTriangle size={15} aria-hidden="true" />
                  <span><strong>This can take hours.</strong> Code Hangar reads every text file and database in {documentScope === "all" ? "all your projects" : "this project"}{includeGenerated ? ", generated folders included," : ""} and every AI conversation on this PC, and keeps the disk busy. It runs in the background: keep working, and press Stop at any time. Not read: folders outside your projects{includeGenerated ? "" : ", generated folders"}, files with no text (images, videos, archives, programs), and private and protected files. Text inside compressed files isn't found.</span>
                </p>
              ) : null}
              {searchLevel === "everything" && setIncludeGenerated ? (
                <label className="toggle-row search-generated-choice" data-help="Generated folders are filled by tools, not written by you: installed libraries, build output and caches.">
                  <input type="checkbox" checked={includeGenerated} onChange={(event) => setIncludeGenerated(event.target.checked)} />
                  <span>
                    <strong>Also read generated folders</strong>
                    <small>{GENERATED_FOLDERS_HELP}</small>
                  </span>
                </label>
              ) : null}
              {searchLevel === "everything" ? null : searchLevel === "conversations" ? (
                <p className="search-level-warning calm" role="note">
                  <span>Reads every AI conversation on this PC, however long. This can take several minutes; it runs in the background and Stop is always there.</span>
                </p>
              ) : null}
            </fieldset>
          ) : (
            <button type="button" className="search-scope-notice" onClick={() => setCodeChoiceOpen(true)} data-help="Choose whether to also search code files, AI conversations or everything.">
              <FileText size={14} aria-hidden="true" />
              <span>{markdownOnly ? "Searching Markdown files only." : "Searching project docs only."} <strong>Search more…</strong></span>
            </button>
          )
        ) : null}
        {queryError ? <p className="warning-inline" role="alert">{queryError}</p> : null}
        <button className="action-button" type="submit" disabled={!searchEnabled} data-help={scopeNeedsProject ? "Pick one project first, or set Where to search to All projects." : queryError ?? (documentQuery.trim().length < 2 ? "Type at least two characters first." : "Search once with these filters. Searching only reads your files.")}>{documentSearching ? "Searching…" : "Search"}</button>
        {documentSearchError ? <p className="warning-inline" role="alert">{documentSearchError}</p> : null}
      </form>
      {showDocumentResults && !documentSearching ? (
        <p className="muted result-empty">
          {documentHits.length === documentLimit && (documentSearchTruncated || codeSearchTruncated || deepSearchStatus?.truncated)
            ? `Showing the first ${documentLimit} results. ${documentLimit < DOCUMENT_SEARCH_MAX_RESULTS ? "Change Show at most under More filters to see more." : "Narrow your search to see other matches."}`
            : searchLevel === "conversations" || searchLevel === "everything"
            ? `Found ${docHits}${documentSearchTruncated ? "+" : ""} doc${docHits === 1 && !documentSearchTruncated ? "" : "s"}${codeHits > 0 ? `, ${codeHits} code file${codeHits === 1 ? "" : "s"}` : ""} and ${deepHits}${deepSearchStatus?.truncated ? "+" : ""} more result${deepHits === 1 ? "" : "s"}${deepSearching ? " so far" : ""}.`
            : codeHits > 0 || includeCode
            ? `Found ${docHits}${documentSearchTruncated ? "+" : ""} doc${docHits === 1 && !documentSearchTruncated ? "" : "s"}${codeSearching ? "" : ` and ${codeHits}${codeSearchTruncated ? "+" : ""} code file${codeHits === 1 && !codeSearchTruncated ? "" : "s"}`}.`
            : `Found ${documentHits.length}${documentSearchTruncated ? "+" : ""} file${documentHits.length === 1 && !documentSearchTruncated ? "" : "s"}.`}
        </p>
      ) : null}
      {showDocumentResults && !documentSearching && codeSearching ? (
        <p className="search-progress-row" role="status">
          <Loader2 className="spin" size={15} /> Reading code files…
          {stopCodeSearch ? <button type="button" className="secondary-button compact" onClick={stopCodeSearch} data-help="Stop reading code files. The docs already found stay.">Stop</button> : null}
        </p>
      ) : null}
      {showDocumentResults && !documentSearching && (codeSearchNote ?? codeNotRead) ? <p className="warning-inline" role="status">{codeSearchNote ?? codeNotRead}</p> : null}
      {showDocumentResults && !documentSearching && deepSearching ? (
        <div className="search-progress-row deep-search-progress" role="status">
          <Loader2 className="spin" size={15} />
          <span>
            <strong>{deepSearchStatus?.phase ?? "Starting"}…</strong>{" "}
            {deepSearchStatus ? `${deepSearchStatus.filesRead.toLocaleString()} read · ${formatBytes(deepSearchStatus.bytesRead)} · ${elapsedLabel(deepSearchStatus.elapsedMs)}` : null}
            {deepSearchStatus?.current ? <small className="deep-search-current">{deepSearchStatus.current}</small> : null}
          </span>
          {stopDeepSearch ? <button type="button" className="secondary-button compact" onClick={stopDeepSearch} data-help="Stop the search. The results found so far stay.">Stop</button> : null}
        </div>
      ) : null}
      {showDocumentResults && !documentSearching && !deepSearching && searchLevel === "everything" && !includeGenerated && (deepSearchStatus?.generatedFoldersSkipped ?? 0) > 0 ? (
        <p className="muted filter-note" role="status">
          Left out {deepSearchStatus!.generatedFoldersSkipped.toLocaleString()} generated folder{deepSearchStatus!.generatedFoldersSkipped === 1 ? "" : "s"} (installed libraries, build output, caches). To search them too, tick Also read generated folders and search again.
        </p>
      ) : null}
      {showDocumentResults && !documentSearching && deepSearchNote ? <p className="warning-inline" role="status">{deepSearchNote}</p> : null}
      <div className="search-hits">
        {documentSearching ? <p className="search-progress-row" role="status"><Loader2 className="spin" size={15} /> Searching inside files…</p> : null}
        {showDocumentResults && !documentSearching && !stillReading && documentHits.length === 0 ? (
          <div className="empty-action-panel">
            <div className="empty-action-copy">
              <strong>{codeNotRead ? "Nothing found in the files that were read." : searchLevel === "docs" && markdownOnly ? "No Markdown files contain these words." : NOTHING_FOUND[searchLevel]}</strong>
              <span>{codeNotRead ? null : searchLevel === "docs" && markdownOnly ? "Only Markdown files (.md) are searched." : SEARCHED[searchLevel]} Private or protected files, and files not scanned yet, aren't searched. Try a different scope, or other words.</span>
              {searchLevel === "docs" && hasCjkText(documentQuery) ? <span>{CJK_DOCS_NOTE}</span> : null}
            </div>
            <div className="empty-action-buttons">
              <button type="button" className="secondary-button compact" onClick={() => {
                const kind = markdownOnly ? "context" : "markdown";
                setDocumentKind(kind);
                void runDocumentSearch({ kind });
              }}>{markdownOnly ? "Search project docs" : "Search all Markdown files"}</button>
              {documentScope !== "all" ? (
                <button type="button" className="secondary-button compact" data-help="Search again across all your projects." onClick={() => {
                  setDocumentScope("all");
                  void runDocumentSearch({ scope: "all" });
                }}>Search all projects</button>
              ) : null}
              {documentPathFilter.trim() || documentNameFilter.trim() ? (
                <button type="button" className="secondary-button compact" data-help="Clear Path contains and Name contains, then search again." onClick={() => {
                  setDocumentPathFilter("");
                  setDocumentNameFilter("");
                  void runDocumentSearch({ clearAdvanced: true });
                }}>Clear extra filters and search again</button>
              ) : null}
            </div>
          </div>
        ) : null}
        {showDocumentResults && !documentSearching ? documentHits.map((hit) => {
          const projectName = projectNameById.get(hit.projectId);
          const pathLabel = documentHitPathLabel(hit, projectName);
          const snippet = documentHitSnippet(hit);
          const kind = hit.kind ?? "doc";
          const isCode = kind === "code";
          const isDeep = kind === "conversation" || kind === "file" || kind === "database";
          const inList = hit.nodeId > 0;
          return (
            <button
              className={`hit-row document-hit-row${isCode ? " code-hit-row" : ""}${isDeep ? ` deep-hit-row ${kind}-hit-row` : ""}`}
              key={hit.deepJobId ? `${hit.deepJobId}:${hit.deepHitId}` : `${hit.kind ?? "doc"}:${hit.projectId}:${hit.nodeId}`}
              type="button"
              data-help={hitHelp(kind, hit.title, pathLabel, inList)}
              onClick={() => (isDeep && openDeepHit ? openDeepHit(hit) : openDocumentHit(hit.nodeId, hit.projectId))}
              onContextMenu={(event) => { if (inList) showFileMenu({ nodeId: hit.nodeId, projectId: hit.projectId, path: hit.path, label: hit.title }, event); }}
            >
              <div className="hit-row-title">
                <HitKindIcon kind={kind} />
                <strong>{hit.title}</strong>
                <span className="hit-path-pill">{kind === "conversation" ? `${hit.path} conversation` : pathLabel}</span>
              </div>
              {snippet ? <small className="hit-snippet">{snippet}</small> : null}
            </button>
          );
        }) : null}
      </div>
      {documentSearchRan && safeManageProject ? (
        <div className="project-next-step" data-help="What you can do next with these results.">
          <div>
            <strong>Next</strong>
            <span>
              Open {safeManageProject.name} to read these files in place{documentScope !== "all" ? ", or run the same search in all your projects" : ""}.
            </span>
          </div>
          {openProject ? (
            <button type="button" onClick={() => openProject(safeManageProject.id)} data-help={`Open ${safeManageProject.name} with its files and project docs.`}>
              <FolderOpen size={15} />
              Open project
            </button>
          ) : null}
          {documentScope !== "all" ? (
            <button type="button" onClick={() => {
              setDocumentScope("all");
              void runDocumentSearch({ scope: "all" });
            }} data-help="Run the same search across all your projects.">
              <Search size={15} />
              Search all projects
            </button>
          ) : null}
          <button type="button" className="secondary-button" onClick={showReview} data-help={`Open Review & clean for ${safeManageProject.name} to see what it uses and shares. Opening it changes nothing.`}>
            <ListChecks size={15} />
            Review &amp; clean
          </button>
        </div>
      ) : null}
    </section>
  );
}

/** The four depths of Search inside files, shallow to deep. */
export const SEARCH_LEVELS: { value: DocumentSearchLevel; label: string; detail: string }[] = [
  { value: "docs", label: "Project docs", detail: "README, AGENTS.md, docs and the like. Searched in an instant." },
  { value: "code", label: "Docs and code files", detail: "Code is read when you search, so it takes longer than docs." },
  { value: "conversations", label: "Docs, code and AI conversations", detail: "Every AI conversation on this PC, however long. Can take several minutes." },
  { value: "everything", label: "Everything, databases included", detail: "Every text file and database in your projects, and every AI conversation on this PC. Can take hours." }
];

/** Project docs search splits words at spaces and punctuation, so a Japanese,
 * Chinese or Korean word inside a sentence isn't found there (a limit of
 * the docs index, not a bug). Said where the person meets it: no results. */
export const CJK_DOCS_NOTE = "Project docs finds a Japanese, Chinese or Korean word only when it stands on its own, not inside a sentence. Everything, databases included searches every text file in your projects (it can take hours) and finds it.";

/** Whether the words to find hold Japanese, Chinese or Korean characters. */
export function hasCjkText(query: string) {
  return /[぀-ヿ㐀-䶿一-鿿가-힯豈-﫿]/.test(query);
}

const NOTHING_FOUND: Record<DocumentSearchLevel, string> = {
  docs: "No project docs contain these words.",
  code: "No project docs or code files contain these words.",
  conversations: "No project docs, code files or AI conversations contain these words.",
  everything: "Nothing searched contains these words."
};

/** Why Search everything leaves generated folders out unless asked. */
export const GENERATED_FOLDERS_HELP = "Folders that tools fill by themselves: installed libraries (node_modules, .venv), build output (target, dist, build), caches, Git's own store and other working copies of the project (Git worktrees). What's in them is almost always a copy of text written somewhere else, so they're left out: reading them can make the search many times longer and buries real results under repeats. Tick this only if what you're looking for is inside one of them.";

const SEARCHED: Record<DocumentSearchLevel, string> = {
  docs: "Only project docs are searched.",
  code: "Project docs and code files were searched.",
  conversations: "Project docs, code files and AI conversations were searched.",
  everything: "Every text file and database in the projects searched, and every AI conversation on this PC, was read as far as it could be. Not read: folders outside your projects, generated folders (unless ticked), and files with no text, like images, videos, archives and programs."
};

function HitKindIcon({ kind }: { kind: NonNullable<DocumentHit["kind"]> }) {
  switch (kind) {
    case "code":
      return <FileCode2 className="hit-kind-icon code" size={15} aria-label="Code file" />;
    case "conversation":
      return <MessageSquare className="hit-kind-icon conversation" size={15} aria-label="AI conversation" />;
    case "database":
      return <Database className="hit-kind-icon database" size={15} aria-label="Database" />;
    case "file":
      return <File className="hit-kind-icon file" size={15} aria-label="File" />;
    default:
      return <FileText className="hit-kind-icon doc" size={15} aria-label="Project doc" />;
  }
}

function hitHelp(kind: NonNullable<DocumentHit["kind"]>, title: string, pathLabel: string, inList: boolean) {
  if (kind === "conversation") return `Open the conversation ${title}. Opening it only reads it.`;
  if (kind === "database") return `Show the database ${title} (${pathLabel}) in File Explorer. Nothing is opened or changed.`;
  if (kind === "file" && !inList) return `Show ${title} (${pathLabel}) in File Explorer. Nothing is opened or changed.`;
  return `${kind === "code" ? "Open the code file" : "Open"} ${title} (${pathLabel}). Opening it only reads it. Right-click for more actions.`;
}

function elapsedLabel(ms: number) {
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 1) return `${Math.max(1, Math.round(ms / 1000))} s`;
  if (minutes < 60) return `${minutes} min`;
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

export function documentHitPathLabel(hit: Pick<DocumentHit, "path"> & Partial<Pick<DocumentHit, "title">>, projectName?: string | null) {
  const displayPath = displayLocalPath(hit.path).trim() || "Top of the project";
  const title = hit.title?.trim();
  const location = title && displayPath.toLowerCase() === title.toLowerCase() ? "Top of the project" : displayPath;
  return projectName ? `${projectName} / ${location}` : location;
}

export function canRunDocumentSearch(
  scope: DocumentSearchScope,
  selectedProjectId: number | null,
  projects?: ReadonlyArray<Pick<ProjectSummary, "id">>
) {
  if (scope === "project") return true;
  if (scope === "current" && projects && !projects.some((project) => project.id === selectedProjectId)) return false;
  return canRunCurrentProjectScope(scope, selectedProjectId);
}

export function canSubmitDocumentSearch(query: string, searching: boolean, currentScopeNeedsProject: boolean, queryError = documentSearchQueryError(query)) {
  return query.trim().length >= 2 && !queryError && !searching && !currentScopeNeedsProject;
}

export function documentSafeManageProject<T extends Pick<ProjectSummary, "id">>(
  scope: DocumentSearchScope,
  selectedProjectId: number | null,
  typedProjectId: number | null,
  projects: readonly T[]
): T | null {
  const scopedProjectId = scope === "current"
    ? selectedProjectId
    : scope === "project"
      ? typedProjectId
      : null;
  // Safe Manage acts on the active sidebar project. A global search has no one
  // owner, and a typed search must not silently send the user to another project.
  if (scopedProjectId == null || scopedProjectId !== selectedProjectId) return null;
  return projects.find((project) => project.id === scopedProjectId) ?? null;
}

export function canRunCurrentProjectScope(scope: "current" | "all" | "file", selectedProjectId: number | null) {
  return scope !== "current" || selectedProjectId != null;
}

export function currentProjectScopeLabel(projects: Array<Pick<ProjectSummary, "id" | "name">>, selectedProjectId: number | null, label = "Current project") {
  const projectName = selectedProjectId == null
    ? null
    : projects.find((project) => project.id === selectedProjectId)?.name ?? null;
  return `${label}${projectName ? `: ${projectName}` : " (pick one in the sidebar)"}`;
}

export function documentHitSnippet(hit: Pick<DocumentHit, "title" | "path" | "snippet">) {
  const snippet = markdownToPlainText(hit.snippet);
  if (!snippet) return null;
  const title = markdownToPlainText(hit.title);
  const path = documentHitPathLabel(hit);
  if (snippet === title || snippet === hit.path.trim() || snippet === path) return null;
  return snippet;
}

export function DiscoverOrphansView({
  orphanMode,
  orphanScope,
  setOrphanScope,
  orphanMinPreset,
  setOrphanMinPreset,
  orphanCustomMiB,
  setOrphanCustomMiB,
  lostStalePreset,
  setLostStalePreset,
  lostKeyword,
  setLostKeyword,
  savedLostPresets,
  lostPresetsReady,
  applyLostPreset,
  orphanAssetKind,
  setOrphanAssetKind,
  orphanMinConfidence,
  setOrphanMinConfidence,
  advancedMode,
  lostSignals,
  toggleLostSignal,
  lostPresetName,
  setLostPresetName,
  saveLostPreset,
  orphanIncludePartial,
  setOrphanIncludePartial,
  orphanLoading,
  orphanSearchError,
  runOrphanSearch,
  stopOrphanAssetSearch,
  lostProjectCandidates,
  showForgottenProjectMenu,
  selectProject,
  showReview,
  setPlanTargetNode,
  buildPreviewPlan,
  orphanCandidates,
  openNode,
  showFileMenu,
  projects,
  selectedProjectId
}: {
  orphanMode: "lost" | "assets";
  orphanScope: "current" | "all";
  setOrphanScope: (value: "current" | "all") => void;
  orphanMinPreset: string;
  setOrphanMinPreset: (value: string) => void;
  orphanCustomMiB: number;
  setOrphanCustomMiB: (value: number) => void;
  lostStalePreset: string;
  setLostStalePreset: (value: string) => void;
  lostKeyword: string;
  setLostKeyword: (value: string) => void;
  savedLostPresets: LostPreset[];
  lostPresetsReady: boolean;
  applyLostPreset: (name: string) => void;
  orphanAssetKind: string;
  setOrphanAssetKind: (value: string) => void;
  orphanMinConfidence: string;
  setOrphanMinConfidence: (value: string) => void;
  advancedMode: boolean;
  lostSignals: string[];
  toggleLostSignal: (id: string) => void;
  lostPresetName: string;
  setLostPresetName: (value: string) => void;
  saveLostPreset: () => void;
  orphanIncludePartial: boolean;
  setOrphanIncludePartial: (value: boolean) => void;
  orphanLoading: boolean;
  orphanSearchError: string | null;
  runOrphanSearch: () => void;
  stopOrphanAssetSearch: () => void;
  lostProjectCandidates: LostProjectCandidates | null;
  showForgottenProjectMenu: (candidate: LostCandidate, event: MouseEvent<HTMLElement>) => void;
  selectProject: (projectId: number) => void;
  showReview: () => void;
  setPlanTargetNode: (target: PlanTarget | null) => void;
  buildPreviewPlan: (nodeId: number) => void;
  orphanCandidates: OrphanCandidates | null;
  openNode: (nodeId: number, projectId: number) => void;
  showFileMenu: (target: FileMenuTarget, event: MouseEvent<HTMLElement>) => void;
  projects: ProjectSummary[];
  selectedProjectId: number | null;
}) {
  const currentScopeNeedsProject = !canRunCurrentProjectScope(orphanScope, selectedProjectId);
  const currentProjectLabel = currentProjectScopeLabel(projects, selectedProjectId);
  const searchSeconds = useElapsedSeconds(orphanLoading);
  const projectNameById = useMemo(
    () => new Map(projects.map((project) => [project.id, project.name])),
    [projects]
  );
  const groupedLostCandidates = useMemo(
    () => groupLostCandidatesForDisplay(lostProjectCandidates?.candidates ?? [], projects),
    [lostProjectCandidates, projects]
  );
  const nestedFolderCount = groupedLostCandidates.folderGroups.reduce(
    (total, group) => total + group.candidates.length,
    0
  );
  // Forgotten projects start at Any size (App.tsx keeps their own size filter)
  // and may keep it in Simple view; small code projects would otherwise never
  // show up.
  const allowAnySize = orphanMode === "lost";
  useEffect(() => {
    const safePreset = searchMinPresetForMode(orphanMinPreset, advancedMode, "100m", allowAnySize);
    if (safePreset !== orphanMinPreset) setOrphanMinPreset(safePreset);
  }, [advancedMode, allowAnySize, orphanMinPreset, setOrphanMinPreset]);
  // "Match only the reasons I tick" needs the reason checkboxes, which only
  // Detailed view shows; in Simple view it would always come back empty.
  useEffect(() => {
    if (!advancedMode && lostStalePreset === "custom") setLostStalePreset("any");
  }, [advancedMode, lostStalePreset, setLostStalePreset]);

  const renderLostCandidate = (candidate: LostCandidate) => {
    const projectName = projectNameById.get(candidate.projectId) ?? null;
    const ownerName = projectName ?? `project ${candidate.projectId}`;
    return (
      <div className="orphan-row" key={`${candidate.candidateKind}-${candidate.navId ?? candidate.projectId}-${candidate.path}`} onContextMenu={(event) => showForgottenProjectMenu(candidate, event)} data-help={`${candidate.displayName} in ${ownerName}. Click to open the project. Right-click for more actions.`}>
        <button className="orphan-row-main" type="button" onClick={() => selectProject(candidate.projectId)} data-help={`Open ${ownerName} to see its files and project docs. Opening it changes nothing.`}>
          <strong>{candidate.displayName}</strong>
          <span className="orphan-row-facts" aria-label="Details">
            {/* A whole project's row is already titled with its name: no "Project: name" chip. */}
            {orphanCandidateFacts({ ...candidate, projectName, confidence: lostCandidateConfidence(candidate) }, "finding").slice(candidate.candidateKind === "project" ? 1 : 0).map((fact) => <span className="orphan-fact-chip" key={fact}>{fact}</span>)}
          </span>
          <span className="orphan-path-pill">{orphanCandidatePathLabel(candidate.path)}</span>
          <span className="orphan-row-facts lost-reason-chips" aria-label="Reasons">
            {lostCandidateReasons(candidate.signals).map((reason) => <span className="signal-chip" key={reason}>{reason}</span>)}
          </span>
          {advancedMode ? <small className="orphan-row-reason">{candidate.reason}</small> : null}
        </button>
        <button className="orphan-row-plan" type="button" data-help={`Run a cleanup check on this ${candidate.candidateKind === "folder" ? "folder" : "project"} in Review & clean. Checking changes nothing.`} onClick={() => {
          selectProject(candidate.projectId);
          showReview();
          if (candidate.candidateKind === "folder" && candidate.nodeId != null) {
            setPlanTargetNode({ nodeId: candidate.nodeId, label: candidate.displayName, kind: "directory" });
            void buildPreviewPlan(candidate.nodeId);
          } else {
            setPlanTargetNode(null);
            void buildPreviewPlan(candidate.projectId);
          }
        }}>Review &amp; clean</button>
      </div>
    );
  };
  return (
    <section className="pane-section">
      <form className="filter-panel" aria-busy={orphanLoading} data-help={orphanMode === "lost"
        ? "Runs only when you press Run search. Results are reasons to look, never advice to delete."
        : "Runs only when you press Run search. A file with no known links may still be needed, so this is never a delete list."} onSubmit={(event) => {
        event.preventDefault();
        if (!orphanLoading && !currentScopeNeedsProject) void runOrphanSearch();
      }}>
        <div className="filter-grid">
          <label data-help="Search the project selected in the sidebar, or all your projects.">
            Where to search
            <select value={orphanScope} onChange={(event) => setOrphanScope(event.target.value as "current" | "all")}>
              <option value="current">{currentProjectLabel}</option>
              <option value="all">All projects</option>
            </select>
          </label>
          <label data-help="Hide anything smaller than this. A smaller size shows more results and takes longer.">
            Only show if bigger than
            <select value={orphanMinPreset} onChange={(event) => setOrphanMinPreset(event.target.value)}>
              <option value="100m">100 MB</option>
              <option value="1g">1 GB</option>
              {advancedMode ? <option value="custom">Custom size (MB)</option> : null}
              {advancedMode || allowAnySize ? <option value="0">Any size</option> : null}
            </select>
          </label>
          {orphanMinPreset === "custom" ? (
            <label data-help="Only show items bigger than this many MB.">
              Custom size (MB)
              <input type="number" min={0} value={orphanCustomMiB} onChange={(event) => setOrphanCustomMiB(Number(event.target.value) || 0)} />
            </label>
          ) : null}
          {orphanMode === "lost" ? (
            <>
              <label data-help={advancedMode ? "Choose which kind of forgotten project to show. Each reason is a hint to look, not proof." : "Each reason is a hint to look, not proof. In Detailed view you can pick reasons one by one and save filters."}>
                Show projects that…
                <select value={lostStalePreset} onChange={(event) => setLostStalePreset(event.target.value)}>
                  <option value="any">…have at least one reason</option>
                  <option value="forgotten">…haven't been opened in Code Hangar</option>
                  <option value="unfinished">…have no project docs, or are named old, draft or test</option>
                  <option value="untracked">…aren't in Git</option>
                  <option value="suspicious">…have two or more reasons</option>
                  {advancedMode ? <option value="custom">…match only the reasons I tick</option> : null}
                </select>
              </label>
              <label data-help="Only show projects or folders whose name or folder contains this word, for example old, archive or a client name.">
                Word in the name or folder
                <input type="text" value={lostKeyword} onChange={(event) => setLostKeyword(event.target.value)} placeholder="optional, e.g. old" />
              </label>
              {shouldShowLostPresetPicker(savedLostPresets) ? (
                <label data-help="Use a set of filters you saved earlier. Saved filters are kept on this PC.">
                  Saved filters
                  <select value="" onChange={(event) => applyLostPreset(event.target.value)}>
                    <option value="">Choose saved filters</option>
                    {savedLostPresets.map((preset) => <option key={preset.name} value={preset.name}>{preset.name}</option>)}
                  </select>
                </label>
              ) : null}
            </>
          ) : (
            <>
              <label data-help="Show only one kind of file.">
                File type
                <select value={orphanAssetKind} onChange={(event) => setOrphanAssetKind(event.target.value)}>
                  <option value="all">All kinds</option>
                  <option value="image">Images</option>
                  <option value="media">Images, video and audio</option>
                  <option value="model">Models</option>
                  <option value="data">Data and archives</option>
                </select>
              </label>
              <label data-help="Very likely means the file's name or folder also says unused or orphan. This isn't a safety rating.">
                How sure
                <select value={orphanMinConfidence} onChange={(event) => setOrphanMinConfidence(event.target.value)}>
                  <option value="Low">Any</option>
                  <option value="Medium">Very likely only</option>
                </select>
              </label>
            </>
          )}
        </div>
        {orphanMode === "lost" && advancedMode ? (
          <details className="advanced-filter-details">
            <summary data-help="Pick reasons one by one, and save these filters to use again later.">Reasons to match and saved filters</summary>
            <div className="signal-grid" role="group" aria-label="Reasons to match">
              {LOST_SIGNAL_OPTIONS.map((signal) => (
                <label className="check-row compact" key={signal.id} data-help={signal.help}>
                  <input type="checkbox" checked={lostSignals.includes(signal.id)} onChange={() => toggleLostSignal(signal.id)} />
                  {signal.label}
                </label>
              ))}
            </div>
            <div className="preset-save-row">
              <input type="text" value={lostPresetName} disabled={!lostPresetsReady} onChange={(event) => setLostPresetName(event.target.value)} onKeyDown={(event) => {
                if (event.key !== "Enter") return;
                event.preventDefault();
                saveLostPreset();
              }} placeholder={lostPresetsReady ? "Name for these filters" : "Loading saved filters…"} data-help="Name these filters so you can use them again. They're kept on this PC." />
              <button type="button" disabled={!lostPresetsReady} onClick={saveLostPreset} data-help="Save the filters above under this name. They're kept on this PC.">Save filters</button>
            </div>
          </details>
        ) : orphanMode === "lost" ? null : (
          <p className="muted filter-note">No file in your projects links to these, as far as Code Hangar can tell. That's a hint, not proof: another program may still need them. Nothing is moved or deleted here.</p>
        )}
        <label className="check-row" data-help="Also show folders the scan didn't finish. Their sizes are at least what's shown.">
          <input type="checkbox" checked={orphanIncludePartial} onChange={(event) => setOrphanIncludePartial(event.target.checked)} />
          Include folders not fully scanned
        </label>
        {currentScopeNeedsProject ? <p className="warning-inline">Pick a project in the sidebar, or set Where to search to All projects.</p> : null}
        {orphanMinPreset === "0" && orphanMode !== "lost"
          ? <p className="warning-inline">Any size can check thousands of files. Pick a minimum size or a file type to narrow the search.</p>
          : null}
        <button className="action-button" type="submit" disabled={orphanLoading || currentScopeNeedsProject} data-help={currentScopeNeedsProject ? "Pick a project in the sidebar first, or set Where to search to All projects." : "Search once with these filters. Searching changes nothing."}>{currentScopeNeedsProject ? "Pick a project first" : orphanLoading ? "Searching…" : "Run search"}</button>
        {orphanMode === "assets" && orphanLoading ? (
          <button className="secondary-button" type="button" onClick={stopOrphanAssetSearch}>Stop</button>
        ) : null}
        {orphanSearchError ? <p className="warning-inline" role="alert">{orphanSearchError}</p> : null}
      </form>
      {orphanMode === "lost" ? (
        <div className="orphan-list">
          {orphanLoading ? <p className="search-progress-row" role="status"><Loader2 className="spin" size={15} /> Searching your projects{searchSeconds > 0 ? ` · ${searchSeconds}s` : ""}…</p> : null}
          {!orphanLoading && !lostProjectCandidates ? <p className="muted result-empty">Choose filters, then press Run search.</p> : null}
          {lostProjectCandidates ? (
            <div className="discovery-results-head">
              <p className="discovery-section-head">Possible forgotten projects</p>
              <span className="relationship-count-pill">{orphanResultCountLabel(lostProjectCandidates, false)}</span>
            </div>
          ) : null}
          {lostProjectCandidates && lostProjectCandidates.candidates.length === 0 ? <p className="muted result-empty">{orphanMinPreset === "0" ? `No projects matched these filters. Change “Show projects that…”${lostKeyword.trim() ? ", or remove the word you typed" : ""}.` : "No projects matched these filters. Try Any size, or change “Show projects that…”."}</p> : null}
          {groupedLostCandidates.projectCandidates.length > 0 ? (
            <>
              <div className="discovery-results-head lost-results-subhead">
                <p className="discovery-section-head">Whole projects</p>
                <span className="relationship-count-pill">{groupedLostCandidates.projectCandidates.length}</span>
              </div>
              {groupedLostCandidates.projectCandidates.map(renderLostCandidate)}
            </>
          ) : null}
          {nestedFolderCount > 0 ? (
            <div className="lost-folder-groups">
              <div className="discovery-results-head lost-results-subhead">
                <p className="discovery-section-head">Folders inside projects</p>
                <span className="relationship-count-pill">{nestedFolderCount}</span>
              </div>
              <p className="muted result-empty">Grouped by project. For a model or output folder, a reason is only a hint.</p>
              {groupedLostCandidates.folderGroups.map((group) => (
                <details className="lost-folder-project-group" key={group.projectId}>
                  <summary data-help={`Show the ${group.candidates.length} folder${group.candidates.length === 1 ? "" : "s"} inside ${group.projectName} that match.`}>
                    <span>{group.projectName}</span>
                    <small>{group.candidates.length} folder{group.candidates.length === 1 ? "" : "s"}</small>
                  </summary>
                  <div className="lost-folder-project-list">
                    {group.candidates.map(renderLostCandidate)}
                  </div>
                </details>
              ))}
            </div>
          ) : null}
        </div>
      ) : (
        <div className="orphan-list">
          {orphanLoading ? <p className="search-progress-row" role="status"><Loader2 className="spin" size={15} /> Searching your projects{searchSeconds > 0 ? ` · ${searchSeconds}s` : ""}…</p> : null}
          {!orphanLoading && !orphanCandidates ? <p className="muted result-empty">Choose filters, then press Run search.</p> : null}
          {orphanCandidates ? (
            <div className="discovery-results-head">
              <p className="discovery-section-head">Files with no known links</p>
              <span className="relationship-count-pill">{orphanResultCountLabel(orphanCandidates, false)}</span>
            </div>
          ) : null}
          {orphanNotCheckedNotice(orphanCandidates) ? <p className="warning-inline" role="status">{orphanNotCheckedNotice(orphanCandidates)}</p> : null}
          {orphanCandidates && orphanCandidates.candidates.length === 0 ? <p className="muted result-empty">No files with no known links match these filters{orphanNotCheckedNotice(orphanCandidates) ? " in the projects checked" : ""}.</p> : null}
          {orphanCandidates?.candidates.map((candidate) => (
            <div className="orphan-row" key={`${candidate.projectId}:${candidate.nodeId}`}>
              <button className="orphan-row-main" type="button" onClick={() => void openNode(candidate.nodeId, candidate.projectId)} onContextMenu={(event) => showFileMenu({ nodeId: candidate.nodeId, projectId: candidate.projectId, path: candidate.path, label: candidate.displayName }, event)} data-help={`Open ${candidate.displayName}. Opening it only reads it. Right-click for more actions.`}>
                <strong>{candidate.displayName}</strong>
                <span className="orphan-row-facts" aria-label="Details">
                  {orphanCandidateFacts(candidate).map((fact) => <span className="orphan-fact-chip" key={fact}>{fact}</span>)}
                </span>
                <span className="orphan-path-pill">{orphanCandidatePathLabel(candidate.path)}</span>
                <small className="orphan-row-reason">{orphanAssetReason(candidate.confidence)}{advancedMode && candidate.reason ? ` · ${candidate.reason}` : ""}</small>
              </button>
              <button className="orphan-row-plan" type="button" data-help="Run a cleanup check on this file in Review & clean. Checking changes nothing." onClick={() => {
                selectProject(candidate.projectId);
                setPlanTargetNode({ nodeId: candidate.nodeId, label: candidate.displayName, kind: "file" });
                showReview();
                void buildPreviewPlan(candidate.nodeId);
              }}>Review &amp; clean</button>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

export function duplicateConfirmationGroupKey(
  group: Pick<DuplicateGroup, "sizeBytes" | "hashPartial" | "members">
) {
  return `${group.sizeBytes}:${group.hashPartial}:${group.members
    .map((member) => `${member.projectId}:${member.nodeId}`)
    .sort((left, right) => left.localeCompare(right))
    .join(",")}`;
}

export function DiscoverDuplicatesView({
  duplicateScope,
  setDuplicateScope,
  preview,
  duplicateMinPreset,
  setDuplicateMinPreset,
  duplicateCustomMiB,
  setDuplicateCustomMiB,
  duplicateFileKind,
  setDuplicateFileKind,
  duplicateLimit,
  setDuplicateLimit,
  duplicateLoading,
  duplicateSearchError,
  loadDuplicateCandidates,
  duplicateHasRun,
  duplicateCandidates,
  advancedMode,
  openNode,
  showFileMenu,
  projects,
  selectedProjectId,
  confirmState,
  setConfirmState
}: {
  duplicateScope: "file" | "current" | "all";
  setDuplicateScope: (value: "file" | "current" | "all") => void;
  preview: FilePreview | null;
  duplicateMinPreset: string;
  setDuplicateMinPreset: (value: string) => void;
  duplicateCustomMiB: number;
  setDuplicateCustomMiB: (value: number) => void;
  duplicateFileKind: string;
  setDuplicateFileKind: (value: string) => void;
  duplicateLimit: number;
  setDuplicateLimit: (value: number) => void;
  duplicateLoading: boolean;
  duplicateSearchError: string | null;
  loadDuplicateCandidates: () => void;
  duplicateHasRun: boolean;
  duplicateCandidates: DuplicateCandidates | null;
  advancedMode: boolean;
  openNode: (nodeId: number, projectId: number) => void;
  showFileMenu: (target: FileMenuTarget, event: MouseEvent<HTMLElement>) => void;
  projects: ProjectSummary[];
  selectedProjectId: number | null;
  confirmState: DuplicateConfirmStateMap;
  setConfirmState: Dispatch<SetStateAction<DuplicateConfirmStateMap>>;
}) {
  const currentScopeNeedsProject = !canRunCurrentProjectScope(duplicateScope, selectedProjectId);
  const currentProjectLabel = currentProjectScopeLabel(projects, selectedProjectId);
  const searchSeconds = useElapsedSeconds(duplicateLoading);
  const running = Object.entries(confirmState).filter(([, confirmation]) => confirmation.loading);
  const confirmationRunning = running.length > 0;
  const visibleGroupKeys = useMemo(() => new Set(duplicateCandidates?.groups.map(duplicateConfirmationGroupKey)), [duplicateCandidates]);
  const searchDisabled = duplicateLoading || currentScopeNeedsProject || confirmationRunning;
  const searchActionLabel = currentScopeNeedsProject
    ? "Pick a project first"
    : confirmationRunning
      ? "Finish or stop comparing first"
      : duplicateLoading
        ? "Searching…"
        : "Find possible duplicates";
  const searchActionHelp = currentScopeNeedsProject
    ? "Pick a project in the sidebar first, or set Where to search to All projects."
    : confirmationRunning
      ? "Wait for Compare every byte to finish, or stop it, before searching again."
      : "Finds files with the same size and the same first 64 KB. Nothing is moved or deleted.";
  useEffect(() => {
    const safePreset = searchMinPresetForMode(duplicateMinPreset, advancedMode, "10m");
    if (safePreset !== duplicateMinPreset) setDuplicateMinPreset(safePreset);
  }, [advancedMode, duplicateMinPreset, setDuplicateMinPreset]);

  const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error));

  const confirmGroup = async (groupKey: string, member: DuplicateGroup["members"][number]) => {
    const label = `${member.projectName} · ${displayLocalPath(member.path)}`;
    setConfirmState((prev) => ({ ...prev, [groupKey]: { loading: true, label } }));
    let jobId: string;
    try {
      jobId = await api.confirmDuplicateGroupStart(member.nodeId);
    } catch (error) {
      setConfirmState((prev) => ({ ...prev, [groupKey]: { loading: false, error: errorText(error) } }));
      return;
    }
    setConfirmState((prev) => ({ ...prev, [groupKey]: { loading: true, jobId, label } }));
    // Poll the background job until terminal. Full-hashing streams every byte, so this can run a
    // while on large models; the Cancel button stops it at the next file boundary.
    let failedReads = 0;
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 250));
      let status;
      try {
        status = await api.confirmDuplicateGroupStatus(jobId);
        failedReads = 0;
      } catch (error) {
        // One failed read doesn't end the comparison: it keeps running, so Cancel stays.
        // After several in a row, it is stopped, so nothing keeps reading files unseen.
        failedReads += 1;
        if (failedReads < 5) continue;
        void api.confirmDuplicateGroupCancel(jobId).catch(() => undefined);
        setConfirmState((prev) => ({ ...prev, [groupKey]: { loading: false, error: `${errorText(error)} The comparison was stopped.` } }));
        return;
      }
      if (status.state === "completed") {
        setConfirmState((prev) => ({ ...prev, [groupKey]: { loading: false, jobId, result: status.result ?? undefined, progress: status.progress } }));
        return;
      }
      if (status.state === "cancelled") {
        setConfirmState((prev) => ({ ...prev, [groupKey]: { loading: false } }));
        return;
      }
      if (status.state === "failed") {
        setConfirmState((prev) => ({ ...prev, [groupKey]: { loading: false, error: status.error ?? "The comparison didn't finish." } }));
        return;
      }
      setConfirmState((prev) => ({ ...prev, [groupKey]: { ...prev[groupKey], progress: status.progress } }));
    }
  };

  const cancelConfirm = async (groupKey: string) => {
    const jobId = confirmState[groupKey]?.jobId;
    if (!jobId) return;
    setConfirmState((prev) => ({ ...prev, [groupKey]: { ...prev[groupKey], stopping: true, stopError: undefined } }));
    try {
      await api.confirmDuplicateGroupCancel(jobId);
    } catch (error) {
      setConfirmState((prev) => prev[groupKey]?.jobId === jobId && prev[groupKey].loading
        ? { ...prev, [groupKey]: { ...prev[groupKey], stopping: false, stopError: errorText(error) } }
        : prev);
    }
  };
  const cancelControl = (groupKey: string, job: DuplicateConfirmUiState) => (
    <>
      <button className="action-button subtle" type="button" disabled={!job.jobId || job.stopping}
        data-help="Stops comparing after the current file. Nothing changes." onClick={() => void cancelConfirm(groupKey)}>
        {job.stopping ? "Stopping…" : "Cancel"}
      </button>
      {job.stopError && <small role="alert" className="warning-inline">Couldn&apos;t stop comparing: {job.stopError}</small>}
    </>
  );

  const groupedDuplicates = groupDuplicateGroupsForDisplay(duplicateCandidates?.groups ?? []);
  const renderDuplicateGroup = (group: DuplicateGroup) => {
    const firstMember = group.members[0];
    const groupKey = duplicateConfirmationGroupKey(group);
    const confirm = confirmState[groupKey];
    const confirmedCount = confirm?.result?.confirmedGroups.reduce((acc, confirmedGroup) => acc + confirmedGroup.memberCount, 0) ?? 0;
    return (
      <div className="duplicate-group" key={`${group.id}-${group.hashPartial}`} data-help={`${group.memberCount} files have the same size and the same first 64 KB. Compare every byte reads each file in full to be sure.`}>
        <div className="duplicate-group-summary">
          <strong>{group.memberCount} possible duplicates</strong>
          <span>{formatScanBytes(group.sizeBytes)} each · How sure: {confidenceWord(group.confidence, "hint")}</span>
          <small>Same size, and the first 64 KB match.</small>
          {advancedMode ? (
            <details className="duplicate-technical-match">
              <summary data-help="Show the raw comparison details Code Hangar recorded for this group.">Technical match details</summary>
              <small>{group.reason}</small>
            </details>
          ) : null}
          <small>{discoverSizeWithPartial(group.physicalBytes, group.footprintPartial)} on disk</small>
          {firstMember ? (
            <div className="duplicate-confirm-row">
              <button className="action-button subtle" type="button" disabled={confirm?.loading || Boolean(confirm?.result)} data-help={confirm?.result ? "Every byte of these files has already been compared." : "Reads every byte to check whether the files are identical. Nothing is moved or deleted."} onClick={() => void confirmGroup(groupKey, firstMember)}>
                {confirm?.loading ? <Loader2 className="spin" size={13} /> : null}
                {confirm?.result ? <CheckCircle2 size={13} /> : null}
                {confirm?.loading
                  ? confirm.progress && confirm.progress.totalBytes > 0
                    ? `Comparing… ${Math.round((confirm.progress.bytesHashed / confirm.progress.totalBytes) * 100)}%`
                    : "Comparing…"
                  : confirm?.result
                    ? "Compared"
                    : "Compare every byte"}
              </button>
              {confirm?.loading ? cancelControl(groupKey, confirm) : null}
              {confirm?.error ? <small className="warning-inline">Couldn't compare these files: {confirm.error}</small> : null}
              {confirm?.result && !confirm.loading ? (
                confirmedCount > 0 ? (
                  <small className="duplicate-confirm-result ok"><CheckCircle2 size={14} /> {confirmedCount} identical files · estimated space used only by extra copies: {formatScanBytes(confirm.result.reclaimableBytes)}{confirm.result.partial ? " · some files or sizes could not be verified" : ""}</small>
                ) : (
                  <small className="duplicate-confirm-result muted">{confirm.result.partial ? "No identical files found, but some files were skipped, so the comparison is incomplete" : "Every byte was compared: these files are not identical"}</small>
                )
              ) : null}
            </div>
          ) : null}
        </div>
        <div className="duplicate-member-list">
          {group.members.map((member) => (
            <button className="duplicate-member-row" type="button" key={`${member.projectId}:${member.nodeId}`} onClick={() => void openNode(member.nodeId, member.projectId)} onContextMenu={(event) => showFileMenu({ nodeId: member.nodeId, projectId: member.projectId, path: member.path, label: member.displayName }, event)} data-help={`Open ${member.displayName}. Opening it only reads it. Right-click for more actions.`}>
              <strong>{member.displayName}</strong>
              <span>{member.projectName}</span>
              <small>{member.path} · {discoverSizeWithPartial(member.physicalBytes, member.footprintPartial)} on disk</small>
            </button>
          ))}
        </div>
      </div>
    );
  };

  return (
    <section className="pane-section">
      <form className="filter-panel" aria-busy={duplicateLoading} data-help="Looking for duplicates can read many large files. A size limit and a file type make it faster." onSubmit={(event) => {
        event.preventDefault();
        if (!searchDisabled) void loadDuplicateCandidates();
      }}>
        <div className="filter-grid">
          <label data-help="Look for copies of the open file, inside the selected project, or across all your projects. The open file is fastest.">
            Where to search
            <select value={duplicateScope} onChange={(event) => setDuplicateScope(event.target.value as "file" | "current" | "all")}>
              <option value="file" disabled={!preview}>Current file{preview ? `: ${preview.displayName}` : " (open a file first)"}</option>
              <option value="current">{currentProjectLabel}</option>
              <option value="all">All projects</option>
            </select>
          </label>
          <label data-help="Hide files smaller than this. A bigger size is faster and shows fewer small files.">
            Only files bigger than
            <select value={duplicateMinPreset} onChange={(event) => setDuplicateMinPreset(event.target.value)}>
              <option value="10m">10 MB</option>
              <option value="100m">100 MB</option>
              <option value="1g">1 GB</option>
              {advancedMode ? <option value="custom">Custom size (MB)</option> : null}
              {advancedMode ? <option value="0">Any size</option> : null}
            </select>
          </label>
          {duplicateMinPreset === "custom" ? (
            <label data-help="Only compare files bigger than this many MB.">
              Custom size (MB)
              <input type="number" min={0} value={duplicateCustomMiB} onChange={(event) => setDuplicateCustomMiB(Number(event.target.value) || 0)} />
            </label>
          ) : null}
          <label data-help="Show only one kind of file. Big models, media and data files usually matter most for space.">
            File type
            <select value={duplicateFileKind} onChange={(event) => setDuplicateFileKind(event.target.value)}>
              <option value="all">All kinds</option>
              <option value="model">Models</option>
              <option value="media">Images, video and audio</option>
              <option value="data">Data and archives</option>
            </select>
          </label>
          <label data-help="How many groups of possible duplicates to show. Showing all can take longer.">
            Groups to show
            <select value={duplicateLimit} onChange={(event) => setDuplicateLimit(Number(event.target.value))}>
              <option value={10}>10</option>
              <option value={25}>25</option>
              <option value={50}>50</option>
              <option value={0}>All</option>
            </select>
          </label>
        </div>
        {duplicateScope === "file" ? <p className="muted filter-note">This compares size and the first 64 KB only. Use Compare every byte on a result before you treat files as identical.</p> : null}
        {currentScopeNeedsProject ? <p className="warning-inline">Pick a project in the sidebar, or set Where to search to All projects.</p> : null}
        {duplicateMinPreset === "0" ? <p className="warning-inline">Any size can compare a very large number of files. A size limit or a file type makes it faster.</p> : null}
        {duplicateLimit === 0 ? <p className="warning-inline">Showing all groups can make this page slow. The search reads only the first 64 KB of each file; comparing every byte starts only when you press Compare every byte.</p> : null}
        <button className="action-button" type="submit" disabled={searchDisabled} data-help={searchActionHelp}>{searchActionLabel}</button>
        {duplicateSearchError ? <p className="warning-inline" role="alert">{duplicateSearchError}</p> : null}
        {running.filter(([key]) => !visibleGroupKeys.has(key)).map(([key, job]) => (
          <div className="duplicate-confirm-row" key={key} role="group" aria-label={job.label}>
            <span>Comparing files from the previous search · {job.label}</span>
            {cancelControl(key, job)}
          </div>
        ))}
      </form>
      <dl className="inspector-list small">
        <dt>Groups</dt>
        <dd>{duplicateGroupCountLabel(duplicateCandidates, duplicateHasRun, duplicateLoading)}</dd>
      </dl>
      <p className="muted filter-note">Identical files aren't always extra: a project may need its own copy.</p>
      <div className="duplicate-list">
        {duplicateLoading ? <p className="search-progress-row" role="status"><Loader2 className="spin" size={15} /> Comparing files{searchSeconds > 0 ? ` · ${searchSeconds}s` : ""}…</p> : null}
        {!duplicateHasRun ? <p className="muted result-empty">Choose filters, then press Find possible duplicates.</p> : null}
        {duplicateHasRun && duplicateCandidates && duplicateCandidates.groups.length === 0 ? <p className="muted result-empty">No possible duplicates match these filters.</p> : null}
        {groupedDuplicates.directGroups.map((group) => renderDuplicateGroup(group))}
        {duplicateHasRun && groupedDuplicates.directGroups.length === 0 && groupedDuplicates.cacheGroups.length ? (
          <p className="muted result-empty">Only package caches had possible duplicates. Open Inside package caches below to see them.</p>
        ) : null}
        {groupedDuplicates.cacheGroups.length ? (
          <>
            <details className="graph-cache-group duplicate-cache-group">
              <summary data-help="Show possible duplicates inside package caches such as node_modules or .venv. These can usually be downloaded again, and several projects often share them.">Inside package caches ({groupedDuplicates.cacheGroups.length})</summary>
              <div className="duplicate-cache-list">
                {groupedDuplicates.cacheGroups.map((group) => renderDuplicateGroup(group))}
              </div>
            </details>
            <p className="muted result-empty">{groupedDuplicates.cacheGroups.length} of {duplicateCandidates?.groups.length ?? groupedDuplicates.cacheGroups.length} groups are inside package caches, so they're listed separately. The search itself is the same.</p>
          </>
        ) : null}
      </div>
    </section>
  );
}

export function groupDuplicateGroupsForDisplay(groups: DuplicateGroup[]) {
  const directGroups: DuplicateGroup[] = [];
  const cacheGroups: DuplicateGroup[] = [];
  for (const group of groups) {
    if (isDependencyCacheDuplicateGroup(group)) cacheGroups.push(group);
    else directGroups.push(group);
  }
  return { directGroups, cacheGroups };
}

export function duplicateGroupCountLabel(
  candidates: DuplicateCandidates | null,
  hasRun: boolean,
  loading: boolean
) {
  if (loading) return "searching…";
  if (!hasRun) return "not searched yet";
  const shown = candidates?.groups.length ?? 0;
  const total = candidates?.total ?? 0;
  return total > shown ? `Showing ${shown} of ${total}` : String(total);
}

function isDependencyCacheDuplicateGroup(group: DuplicateGroup) {
  return group.members.length > 0 && group.members.every((member) => textMentionsDependencyCache(member.path));
}
