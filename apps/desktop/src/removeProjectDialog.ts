import type { MutationMoveSummary, OperationPlan, ProjectRemovalSummary, ProjectSummary } from "./types";

/**
 * The person's answer for a project's notes and comments when it leaves Code
 * Hangar's list. Kept, they come back when the same folder is added again.
 * `notesCount` is how many there were, or null when Code Hangar couldn't count.
 */
export interface ListRemovalChoice {
  keepNotes: boolean;
  notesCount: number | null;
  /** Comments on files outside its folder: erased even with Keep. Present only when above zero. */
  unkeepableCount?: number;
}

/** "Also remove its files": move them to a recovery folder, or delete them (Review & clean's Delete…). */
export type RemoveProjectFilesAction = "move" | "delete";

export interface RemoveProjectSelection {
  fromApps: boolean;
  fromHangar: boolean;
  fromDisk: boolean;
  /** With fromDisk: what Review & clean does with its files. Absent means "move". */
  filesAction?: RemoveProjectFilesAction;
  /** What happens to its notes and comments when it leaves Code Hangar's list. */
  notes?: ListRemovalChoice;
}

export interface PendingProjectRemoval {
  project: ProjectSummary;
  rootId: number | null;
  fromApps: boolean;
  fromHangar: boolean;
  /** How its files leave (move or delete); the lists wait until its folder is empty. */
  filesAction?: RemoveProjectFilesAction;
  /** The notes choice made in the Remove dialog, applied when the list removal runs. */
  notes?: ListRemovalChoice;
}

/** Where the count of a project's notes and comments stands in a removal dialog. */
export type RemovalNotesState =
  | { status: "loading" }
  | { status: "ready"; summary: ProjectRemovalSummary }
  | { status: "failed" };

// What the Remove dialogs say and decide (the notes choice, the button label)
// is in removalChoiceWords.ts, which only those lazy views load.

/** "1 comment on a file outside its folder": comments that can't be kept, so they are erased either way. */
export function unkeepableCount(count: number) {
  return count === 1 ? "1 comment on a file outside its folder" : `${count.toLocaleString()} comments on files outside its folder`;
}

/** The sentence added to "Removed X from Code Hangar." about the notes. */
export function listRemovalOutcomeNote(choice: ListRemovalChoice | undefined) {
  if (!choice) return "";
  // Comments on files outside its folder can't be kept, so Keep still erases them.
  const lost = choice.unkeepableCount ?? 0;
  const lostNote = lost > 0 ? ` ${unkeepableCount(lost)} ${lost === 1 ? "was" : "were"} erased.` : "";
  if (choice.notesCount === 0) return lostNote;
  if (choice.keepNotes) return ` Your notes and comments on it are kept. They come back if you add this folder again.${lostNote}`;
  return " Its notes and comments were deleted.";
}

const REMOVAL_APP_LABELS: Record<string, string> = {
  antigravity: "Antigravity",
  cursor: "Cursor",
  codex: "ChatGPT / Codex",
  chatgpt: "ChatGPT / Codex",
  claude: "Claude Code",
  claude_code: "Claude Code",
  hermes: "Hermes",
  opencode: "OpenCode"
};

/** Detection support is broader than reversible registry-removal support. */
export function projectRemovalAppNames(project: Pick<ProjectSummary, "app" | "apps">) {
  return [...new Set([project.app, ...(project.apps ?? [])]
    .filter((app): app is string => Boolean(app))
    .map((app) => REMOVAL_APP_LABELS[app.toLocaleLowerCase()])
    .filter((name): name is string => Boolean(name)))];
}

/** Every AI app Code Hangar can remove a project from, built from the same table so it never drifts. */
export function supportedRemovalAppNames() {
  return [...new Set(Object.values(REMOVAL_APP_LABELS))].join(", ");
}

/** Where one step of a "Remove project" stands after its files moved. */
export type RemovalStepState = "done" | "not-asked" | "waiting" | "failed";

/** The checklist shown after a whole-project move that was part of "Remove project". */
export interface ProjectRemovalResult {
  project: ProjectSummary;
  rootId: number | null;
  /** Files moved to the recovery folder, or deleted when `filesAction` is "delete". */
  filesMoved: number;
  /** How the files left: moved (the default) or deleted from Review & clean. */
  filesAction?: RemoveProjectFilesAction;
  apps: RemovalStepState;
  hangar: RemovalStepState;
  /** Why a list removal is waiting: unsaved changes must be saved or discarded first. */
  waitingForUnsaved?: boolean;
  /** The notes choice to apply when "Remove from lists" finishes the list removal. */
  notes?: ListRemovalChoice;
}

/** What Review & clean does with the files, or null when they stay. */
export function projectRemovalFilesAction(selection: Pick<RemoveProjectSelection, "fromDisk" | "filesAction">): RemoveProjectFilesAction | null {
  return selection.fromDisk ? selection.filesAction ?? "move" : null;
}

/** A disk-review handoff performs no metadata removal before the disk action. */
export function projectRemovalExecution(selection: RemoveProjectSelection) {
  return {
    removeAppsNow: selection.fromApps && !selection.fromDisk,
    removeHangarNow: selection.fromHangar && !selection.fromDisk,
    reviewDisk: selection.fromDisk,
    deferMetadata: selection.fromDisk && (selection.fromApps || selection.fromHangar)
  };
}

/** Listing removal requires a whole-project move, not a scoped move retaining content. */
export function canFinishProjectRemoval(
  pending: PendingProjectRemoval | null,
  target: OperationPlan["target"],
  result: Pick<MutationMoveSummary, "moved" | "skipped" | "failed" | "retainedContent" | "cancelled">
) {
  return pending !== null
    && target.kind === "project"
    && target.nodeId === pending.project.id
    && result.moved > 0
    && !result.retainedContent
    && !result.cancelled
    && result.skipped === 0
    && result.failed === 0;
}
