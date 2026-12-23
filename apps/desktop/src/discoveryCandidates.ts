import type { ProjectDiscoveryCandidate, ProjectDiscoveryReport } from "./types";

// Which project suggestions Find projects lists, and which it hides by default.
// Shared by the lazily loaded Find projects view and by App.tsx, which counts
// the same suggestions for the Find all my projects summary. Keep it free of
// React so both can import it.

export function discoveryBlocksAdd(candidate: ProjectDiscoveryCandidate) {
  return candidate.alreadyRegistered
    || candidate.overlapKind === "inside_registered_root"
    || candidate.overlapKind === "contains_registered_root"
    || candidate.overlapKind === "mixed_overlap";
}

export function shouldShowProjectCandidate(
  candidate: ProjectDiscoveryCandidate,
  showTechnicalCandidates: boolean,
  showLowerConfidence: boolean,
  hasLinkedSession: boolean
) {
  if (candidate.alreadyRegistered || candidate.overlapKind !== "none") return false;
  if (isTechnicalDiscoveryCandidate(candidate)) return showTechnicalCandidates;
  // Any folder a local AI session has actually worked in is a real project,
  // regardless of confidence score. The toggle also reveals session-less folders.
  if (showLowerConfidence) return true;
  return hasLinkedSession;
}

function normalizeDiscoveryPath(path: string) {
  return path.replace(/[\\/]+$/, "").replace(/\\/g, "/").toLocaleLowerCase();
}

export function candidateHasLinkedSession(candidate: ProjectDiscoveryCandidate, linkedPaths: string[]) {
  // Trust the backend's own session-reference signal first: it was matched
  // against every local session during discovery, not just the loaded window,
  // and it canonicalises paths (OneDrive, WSL, case) better than a string match.
  if (candidate.signals.some((signal) => signal.kind === "session_path")) {
    return true;
  }
  const target = normalizeDiscoveryPath(candidate.path);
  if (!target) return false;
  return linkedPaths.some((raw) => {
    const linked = normalizeDiscoveryPath(raw);
    if (!linked) return false;
    return linked === target || linked.startsWith(`${target}/`) || target.startsWith(`${linked}/`);
  });
}

export function isTechnicalDiscoveryCandidate(candidate: ProjectDiscoveryCandidate) {
  if (candidate.projectKind === "technical_candidate") return true;
  const segments = discoveryPathSegments(candidate.path);
  const last = segments[segments.length - 1] ?? "";
  const hiddenTerminalSegments = new Set([
    ".codex",
    ".claude",
    ".gemini",
    ".hermes",
    ".openclaw",
    ".nemoclaw",
    ".continue",
    ".roo",
    ".lmstudio",
    "pinokio"
  ]);
  if (hiddenTerminalSegments.has(last)) return true;
  const hiddenSegments = new Set([
    "sessions",
    "skills",
    "brain",
    "scratch",
    "custom_nodes",
    "models",
    "checkpoints",
    ".vendor",
    ".external",
    "resources",
    "local-agent-mode-sessions",
    "server-logs",
    "site-packages",
    "dist-packages",
    "node_modules",
    ".venv",
    "venv"
  ]);
  if (segments.some((segment) => hiddenSegments.has(segment))) return true;
  return hasDiscoverySegmentSequence(segments, [".gemini", "antigravity"])
    || hasDiscoverySegmentSequence(segments, ["appdata", "roaming"])
    || hasDiscoverySegmentSequence(segments, ["appdata", "local"]);
}

function discoveryPathSegments(path: string) {
  return path.toLocaleLowerCase().split(/[\\/]+/).filter(Boolean);
}

function hasDiscoverySegmentSequence(segments: string[], sequence: string[]) {
  if (sequence.length === 0 || segments.length < sequence.length) return false;
  for (let index = 0; index <= segments.length - sequence.length; index += 1) {
    if (sequence.every((part, offset) => segments[index + offset] === part)) return true;
  }
  return false;
}

export interface DiscoverySummaryCounts {
  /** Every project the search found, including ones already in Code Hangar. */
  foundInTotal: number;
  /** Already in Code Hangar before this search. */
  alreadyInCodeHangar: number;
  /** Suggestions Find projects lists by default and that can still be added. */
  toReview: number;
}

/**
 * Counts for the end of Find all my projects and Search a folder or drive.
 * `addedPaths` are the folders the search just added for the person; they are
 * neither "already in Code Hangar" nor "to review".
 */
export function discoverySummaryCounts(
  report: Pick<ProjectDiscoveryReport, "candidates" | "sessions" | "totalCandidates">,
  addedPaths: ReadonlySet<string> = new Set()
): DiscoverySummaryCounts {
  const linkedPaths = report.sessions.flatMap((session) => session.linkedProjectPaths);
  let alreadyInCodeHangar = 0;
  let toReview = 0;
  for (const candidate of report.candidates) {
    if (addedPaths.has(candidate.path)) continue;
    if (candidate.alreadyRegistered) {
      alreadyInCodeHangar += 1;
      continue;
    }
    if (
      !discoveryBlocksAdd(candidate)
      && shouldShowProjectCandidate(candidate, false, false, candidateHasLinkedSession(candidate, linkedPaths))
    ) {
      toReview += 1;
    }
  }
  return { foundInTotal: report.totalCandidates, alreadyInCodeHangar, toReview };
}
