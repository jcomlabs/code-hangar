import type { DeepScanPhase } from "./addProjectsDialog";

export type DeepScanOutcome =
  | "completed"
  | "partial"
  | "cancelled"
  | "failed"
  | "inventory-not-started"
  | "mapped"
  // The person stopped it before anything was scanned (reading the AI apps'
  // lists, or adding with nothing added yet). Stopping changed nothing.
  | "stopped";

export type DeepScanRecoveryAction = "retry" | "resume" | null;

export type DeepScanBuildProjectState =
  | "queued"
  | "indexing"
  | "processed"
  | "indexed"
  | "partial"
  | "stopped"
  | "failed";

export interface DeepScanTerminalPresentation {
  terminal: boolean;
  inventoryReady: boolean;
  autoDismiss: boolean;
  title: string | null;
  action: DeepScanRecoveryAction;
  actionLabel: string | null;
  readoutLabel: string | null;
}

interface ScanStatusLike {
  jobId: string;
  message?: string;
}

export type DeepScanInventoryStartAttempt<T extends ScanStatusLike> =
  | { kind: "started"; status: T }
  | { kind: "not-started"; error: string };

/**
 * Normalize the inventory-start boundary so a missing job id can never be
 * mistaken for successful completion. This is intentionally backend-agnostic
 * and therefore straightforward to exercise with rejected/null test doubles.
 */
export async function attemptDeepScanInventoryStart<T extends ScanStatusLike>(
  rootIds: number[],
  start: (rootIds: number[]) => Promise<T | null>
): Promise<DeepScanInventoryStartAttempt<T>> {
  if (rootIds.length === 0) {
    return { kind: "not-started", error: "There were no project folders to scan." };
  }
  try {
    const status = await start(rootIds);
    if (!status?.jobId?.trim()) {
      return { kind: "not-started", error: "Code Hangar asked for a scan, but none started." };
    }
    return { kind: "started", status };
  } catch (error) {
    return {
      kind: "not-started",
      error: error instanceof Error ? error.message : String(error)
    };
  }
}

export function deepScanOutcomeFromScanState(state: string): DeepScanOutcome | null {
  switch (state) {
    case "completed":
      return "completed";
    case "partial":
      return "partial";
    case "cancelled":
      return "cancelled";
    case "failed":
    case "unknown":
      return "failed";
    default:
      return null;
  }
}

export function deepScanTerminalPresentation(
  phase: DeepScanPhase,
  outcome: DeepScanOutcome | null | undefined
): DeepScanTerminalPresentation {
  if (phase !== "done") {
    return {
      terminal: false,
      inventoryReady: false,
      autoDismiss: false,
      title: null,
      action: null,
      actionLabel: null,
      readoutLabel: null
    };
  }
  switch (outcome) {
    case "completed":
      return {
        terminal: true,
        inventoryReady: true,
        autoDismiss: false,
        title: "Your projects are ready",
        action: null,
        actionLabel: null,
        readoutLabel: "Done"
      };
    case "partial":
      return {
        terminal: true,
        inventoryReady: false,
        autoDismiss: false,
        title: "Projects added, not fully scanned",
        action: "resume",
        actionLabel: "Resume scan",
        readoutLabel: "Not fully scanned"
      };
    case "cancelled":
      return {
        terminal: true,
        inventoryReady: false,
        autoDismiss: false,
        title: "You stopped the scan",
        action: "resume",
        actionLabel: "Resume scan",
        readoutLabel: "Stopped"
      };
    case "failed":
      return {
        terminal: true,
        inventoryReady: false,
        autoDismiss: false,
        title: "Find all my projects didn't finish",
        action: "retry",
        actionLabel: "Try again",
        readoutLabel: "Didn't finish"
      };
    case "inventory-not-started":
      return {
        terminal: true,
        inventoryReady: false,
        autoDismiss: false,
        title: "Projects added, but not scanned yet",
        action: "retry",
        actionLabel: "Scan them now",
        readoutLabel: null
      };
    case "mapped":
      return {
        terminal: true,
        inventoryReady: false,
        autoDismiss: false,
        title: "No new projects were added",
        action: null,
        actionLabel: null,
        readoutLabel: null
      };
    case "stopped":
      return {
        terminal: true,
        inventoryReady: false,
        autoDismiss: false,
        title: "You stopped Find all my projects",
        action: "retry",
        actionLabel: "Start again",
        readoutLabel: "Stopped"
      };
    default:
      return {
        terminal: true,
        inventoryReady: false,
        autoDismiss: false,
        title: "Code Hangar couldn't tell how this ended",
        action: "retry",
        actionLabel: "Try again",
        readoutLabel: null
      };
  }
}

/** Return a measured percentage without ever promoting an incomplete scan to 100%. */
export function deepScanTerminalPercent(
  outcome: DeepScanOutcome | null | undefined,
  scannedFiles: number,
  estimatedTotalFiles: number | null | undefined
): number | null {
  if (outcome === "completed") return 100;
  if (!estimatedTotalFiles || estimatedTotalFiles <= 0) return null;
  const measured = (Math.max(0, scannedFiles) / estimatedTotalFiles) * 100;
  return Math.min(99, measured);
}

export function deepScanBuildProjectState(
  scanState: string,
  projectIndex: number,
  currentIndex: number,
  workingWithoutKnownRoot: boolean
): DeepScanBuildProjectState {
  switch (scanState) {
    case "completed":
      return "indexed";
    case "partial":
      return "partial";
    case "cancelled":
      return "stopped";
    case "failed":
    case "unknown":
      return "failed";
    default:
      if (currentIndex >= 0 && projectIndex >= 0 && projectIndex < currentIndex) return "processed";
      if (currentIndex >= 0 && projectIndex === currentIndex) return "indexing";
      if (currentIndex < 0 && workingWithoutKnownRoot) return "indexing";
      return "queued";
  }
}

/** Said when Find all my projects was stopped before anything was added. */
export const DEEP_SCAN_STOPPED_NOTHING_ADDED = "Stopped. Nothing was added.";

/** Said when Find all my projects was stopped while it was adding projects. */
export function deepScanStoppedWhileAddingNote(addedCount: number): string {
  if (addedCount <= 0) return DEEP_SCAN_STOPPED_NOTHING_ADDED;
  const projects = addedCount === 1 ? "1 project added so far was" : `${addedCount} projects added so far were`;
  return `Stopped. ${projects} kept, and nothing else was added. Their files aren't scanned yet: press Scan them now when you're ready.`;
}

/** What the panel says between Stop and the next safe point. */
export function deepScanStoppingNote(phase: DeepScanPhase): string {
  return phase === "registering"
    ? "Stopping after the project being added now…"
    : phase === "building"
      ? "Stopping as soon as the scan has started…"
      : "Stopping…";
}
