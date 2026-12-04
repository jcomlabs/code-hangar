import { displayLocalPath } from "./ui";
import type { ProjectSummary, ScanStatus } from "./types";

/**
 * What the status bar says while a scan runs in Simple view. Detailed view
 * keeps the full readout (rate, threads, bottleneck); this line only says what
 * is happening now, in plain words, and never rounds a running scan up to 100%.
 */
export function simpleScanReadout({
  status,
  percent,
  timeText,
  target
}: {
  status: Pick<ScanStatus, "state" | "scanPhase" | "scannedFiles" | "partial">;
  percent: number | null;
  timeText: string;
  target?: string | null;
}): string {
  const name = target?.trim() || null;
  if (status.state === "cancelling" || status.scanPhase === "cancelling") {
    return `Stopping the scan${name ? ` of ${name}` : ""}… What's already read is kept.`;
  }
  if (status.scanPhase === "estimating") return `Counting files${name ? ` in ${name}` : ""}…`;
  if (status.scanPhase === "persisting") return `Saving results${name ? ` for ${name}` : ""}…`;
  if (status.scanPhase === "finalizing") return `Adding up folder sizes${name ? ` for ${name}` : ""}…`;
  const partial = status.partial || status.state === "partial";
  const files = status.scannedFiles.toLocaleString();
  const fileWord = status.scannedFiles === 1 ? "file" : "files";
  const progress = percent != null && !partial
    ? ` ${Math.min(99, Math.floor(percent))}%`
    : ` ${partial ? "at least " : ""}${files} ${fileWord} so far`;
  // scanProgressParts gives "about 2m 5s left" once it can estimate, and
  // "2m so far" before that; only the first is worth a place in this line.
  const left = /^about .+ left$/.test(timeText) ? ` · ${timeText}` : "";
  return `Scanning${name ? ` ${name}` : ""}…${progress}${left}`;
}

function comparablePath(path: string): string {
  return path
    .replace(/\\/g, "/")
    .replace(/^\/\/\?\/UNC\//i, "//")
    .replace(/^\/\/\?\//i, "")
    .replace(/\/+$/g, "")
    .toLocaleLowerCase();
}

/**
 * The projects a scan job covers. A project's `scanRootId` is often null even
 * when its folder is the scanned root (the list joins them by the exact stored
 * path), so a project whose folder is one of the scanned folders counts too.
 * Matching by id alone sent "Open the project" after Add to Code Hangar to the
 * Overview instead of the project that was just added.
 */
export function projectsInScan<T extends Pick<ProjectSummary, "scanRootId"> & { path?: string }>(
  status: Pick<ScanStatus, "rootIds"> & { rootPaths?: readonly string[] },
  projects: readonly T[]
): T[] {
  const rootPaths = new Set((status.rootPaths ?? []).map(comparablePath));
  return projects.filter((project) => (
    (project.scanRootId != null && status.rootIds.includes(project.scanRootId))
    || (typeof project.path === "string" && rootPaths.has(comparablePath(project.path)))
  ));
}

/** The project (or projects) a scan job covers, by name rather than by id. */
export function scanTargetName(
  status: Pick<ScanStatus, "rootIds" | "rootPaths">,
  projects: readonly (Pick<ProjectSummary, "name" | "scanRootId"> & { path?: string })[]
): string | null {
  const scanned = projectsInScan(status, projects);
  if (scanned.length === 1) return scanned[0].name;
  if (scanned.length > 1) return `${scanned.length} projects`;
  if (status.rootPaths.length > 1) return `${status.rootPaths.length} folders`;
  const firstPath = status.rootPaths[0];
  if (!firstPath) return null;
  return displayLocalPath(firstPath).split(/[\\/]/).filter(Boolean).at(-1) ?? null;
}
