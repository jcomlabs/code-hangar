import { canFinishProjectRemovalAfterDelete } from "./removalChoiceWords";
import { listRemovalOutcomeNote, type PendingProjectRemoval, type ProjectRemovalResult } from "./removeProjectDialog";
import type { DeleteSummary, OperationPlan, ProjectSummary } from "./types";

// What App does after Review & clean's Delete reports a result. Loaded on
// demand by useReviewDelete, so its wording stays out of the main chunk.

/** The status-bar line after the dialog reports a result; the card carries the detail. */
export function reviewDeleteStatusLine(summary: DeleteSummary): string {
  if (summary.outcomeUnknown) return "Code Hangar can't confirm how the delete ended. Don't start it again. File actions are paused until the check finishes.";
  if (summary.putBack) return "Windows deleted an item instead of sending it to the Recycle Bin, so Code Hangar put its files back and stopped. The details are in Review & clean.";
  if (summary.stopped) return "You stopped it. The details are in Review & clean.";
  const count = summary.doneFiles.toLocaleString();
  const files = summary.doneFiles === 1 ? "file" : "files";
  if (summary.mode === "recycleBin") return `Sent ${count} ${files} to the Recycle Bin. The details are in Review & clean.`;
  return `Deleted ${count} ${files}. The details are in Review & clean.`;
}

export interface RemovalAfterDeleteOps {
  blockCatalogRemovalForDrafts: (projectIds: readonly number[]) => boolean;
  removeProjectFromApps: (project: ProjectSummary, armUndo: boolean) => Promise<boolean>;
  /** Removes the project (or its scan folder) from Code Hangar's list. */
  unregister: (pending: PendingProjectRemoval) => Promise<void>;
  clearRemovedProjectWorkspace: (projectId: number) => void;
  setRemovalResult: (result: ProjectRemovalResult) => void;
  setMutationMessage: (message: string) => void;
  setStatusText: (message: string) => void;
  /** Drops the waiting Remove… (pendingPostMoveUnregister and its banner). */
  clearPending: () => void;
  describeError: (error: unknown) => string;
}

export type RemovalAfterDelete =
  /** No Remove… was waiting for this delete. */
  | { kind: "none" }
  /** The delete left something behind: the project stays listed and the Remove… keeps waiting. */
  | { kind: "stillWaiting" }
  /** The person stopped, Windows put files back or the outcome is unknown: the Remove… ended. */
  | { kind: "dropped" }
  | { kind: "finished"; removedFrom: string | null };

/**
 * After a whole-project delete that a "Remove…" was waiting for. The project
 * leaves its lists only when its folder ended up empty and was removed and the
 * delete finished cleanly (canFinishProjectRemovalAfterDelete). The same draft
 * guard and the same commands run as after a move.
 */
export async function finishRemovalAfterDelete(
  pending: PendingProjectRemoval | null,
  target: OperationPlan["target"],
  summary: DeleteSummary,
  ops: RemovalAfterDeleteOps
): Promise<RemovalAfterDelete> {
  if (!pending || pending.filesAction !== "delete" || target.kind !== "project" || target.nodeId !== pending.project.id) {
    return { kind: "none" };
  }
  const name = pending.project.name;
  if (summary.stopped || summary.outcomeUnknown || summary.putBack) {
    ops.clearPending();
    ops.setStatusText(`${name} stays in your AI apps and in Code Hangar, because the delete didn't finish. To remove it from its lists, start Remove… again.`);
    return { kind: "dropped" };
  }
  if (!canFinishProjectRemovalAfterDelete(summary)) {
    return { kind: "stillWaiting" };
  }
  ops.clearPending();
  const base = { project: pending.project, rootId: pending.rootId, filesMoved: summary.doneFiles, filesAction: "delete" as const, notes: pending.notes };
  const appsDone = pending.fromApps ? "done" as const : "not-asked" as const;
  try {
    if (pending.fromHangar && ops.blockCatalogRemovalForDrafts([pending.project.id])) {
      ops.setRemovalResult({ ...base, apps: pending.fromApps ? "waiting" : "not-asked", hangar: "waiting", waitingForUnsaved: true });
      ops.setMutationMessage(`${name}'s files were deleted. It's still listed in your AI apps and in Code Hangar because it has unsaved changes. Save or discard them, then press Remove from lists.`);
      return { kind: "finished", removedFrom: null };
    }
    if (pending.fromApps && !(await ops.removeProjectFromApps(pending.project, false))) {
      ops.setRemovalResult({ ...base, apps: "failed", hangar: pending.fromHangar ? "waiting" : "not-asked" });
      ops.setMutationMessage(`${name}'s files were deleted, but removing it from its AI apps didn't work. It stays in Code Hangar so you can try again with Remove from lists.`);
      return { kind: "finished", removedFrom: null };
    }
    if (pending.fromHangar) {
      if (ops.blockCatalogRemovalForDrafts([pending.project.id])) {
        ops.setRemovalResult({ ...base, apps: appsDone, hangar: "waiting", waitingForUnsaved: true });
        ops.setMutationMessage(`${name}'s files were deleted${pending.fromApps ? " and it was removed from its AI apps" : ""}. It's still in Code Hangar because it has unsaved changes. Save or discard them, then press Remove from lists.`);
        return { kind: "finished", removedFrom: pending.fromApps ? "your AI apps" : null };
      }
      await ops.unregister(pending);
      ops.setRemovalResult({ ...base, apps: appsDone, hangar: "done" });
      ops.clearRemovedProjectWorkspace(pending.project.id);
      ops.setStatusText(`${name}: files deleted${pending.fromApps ? ", removed from its AI apps" : ""} and removed from Code Hangar.${listRemovalOutcomeNote(pending.notes)}`);
      return { kind: "finished", removedFrom: pending.fromApps ? "your AI apps and from Code Hangar" : "Code Hangar" };
    }
    ops.setRemovalResult({ ...base, apps: appsDone, hangar: "not-asked" });
    ops.setStatusText(`${name}: files deleted${pending.fromApps ? " and removed from its AI apps" : ""}.`);
    return { kind: "finished", removedFrom: pending.fromApps ? "your AI apps" : null };
  } catch (error) {
    ops.setRemovalResult({ ...base, apps: appsDone, hangar: "failed" });
    ops.setMutationMessage(`${name}'s files were deleted, but removing it from Code Hangar didn't work: ${ops.describeError(error)}. Press Remove from lists to try again.`);
    return { kind: "finished", removedFrom: pending.fromApps ? "your AI apps" : null };
  }
}
