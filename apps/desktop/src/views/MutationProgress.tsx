import { CircleStop, Loader2 } from "lucide-react";

import type { MutationProgress, ReviewDeleteMode } from "../types";
import { formatBytes } from "../ui";

/**
 * Review & clean's Delete: which way the files go. The phase alone says
 * "delete" for both Back up, then delete and Delete permanently, so the
 * dialog passes the mode it started.
 */
export type ProgressDeleteMode = ReviewDeleteMode;

/** The headline for a running backup, move or delete, and the reassurance that goes with it. */
export function mutationProgressCopy(progress: MutationProgress, deleteMode?: ProgressDeleteMode | null): {
  title: string;
  reassurance: string;
  counts: string;
} {
  if (progress.phase === "delete" || progress.phase === "recycle") return deleteProgressCopy(progress, deleteMode ?? null);
  const backup = progress.phase === "backup";
  // Step 1 of Back up, then delete: the files stay until step 2.
  if (backup && deleteMode === "backupThenDelete") {
    return {
      title: progress.cancelling ? "Stopping the backup…" : "Step 1 of 2 · Backing up…",
      reassurance: progress.cancelling
        ? "It stops after the file being copied now. Nothing was deleted."
        : "Stop keeps your files where they are.",
      counts: progressCounts(progress, "file")
    };
  }
  const title = progress.cancelling
    ? backup
      ? "Stopping the backup…"
      : "Stopping the move…"
    : backup
      ? "Backing up"
      : "Moving to the recovery folder";
  const reassurance = progress.cancelling
    ? backup
      ? "It stops after the file it's on, so no file is ever cut off halfway. A stopped backup isn't a backup."
      : "It stops after the file it's on, so no file is ever cut off halfway. Files already moved go back into the project if their place is still free. Their copies stay in the recovery folder either way, so nothing is lost."
    : backup
      ? "Copying each file and checking the copy. Your originals stay where they are."
      : "Nothing is deleted. Everything moved so far can be restored from Recovery.";
  return { title, reassurance, counts: progressCounts(progress, "file") };
}

function progressCounts(progress: MutationProgress, unit: "file" | "item") {
  return progress.totalItems > 0
    ? `${progress.doneItems.toLocaleString()} of ${progress.totalItems.toLocaleString()} ${unit}${progress.totalItems === 1 ? "" : "s"}${
        progress.totalBytes > 0 ? ` · ${formatBytes(progress.doneBytes)} of ${formatBytes(progress.totalBytes)}` : ""
      }`
    : "Preparing…";
}

/** Screen 6: a running delete never says "Nothing is deleted". */
function deleteProgressCopy(progress: MutationProgress, deleteMode: ProgressDeleteMode | null) {
  const recycle = progress.phase === "recycle" || deleteMode === "recycleBin";
  const title = progress.cancelling
    ? "Stopping after the file being deleted now…"
    : recycle
      ? "Sending to the Recycle Bin…"
      : deleteMode === "backupThenDelete"
        ? "Step 2 of 2 · Deleting…"
        : deleteMode === "noBackup"
          ? "Deleting permanently…"
          : "Deleting…";
  const reassurance = progress.cancelling
    ? recycle
      ? "Items already in the Recycle Bin stay there. The rest stay in the project."
      : "Files already deleted stay deleted. The rest stay in the project."
    : "Stop keeps the rest in the project.";
  return { title, reassurance, counts: progressCounts(progress, recycle ? "item" : "file") };
}

/** What Stop does to a running backup, move or delete. The running-tasks panel asks with these same words. */
export function mutationStopHelp(progress: Pick<MutationProgress, "phase">, deleteMode: ProgressDeleteMode | null = null): string {
  if (progress.phase === "delete" || progress.phase === "recycle") {
    return "Stops after the file being deleted now. Files already deleted stay deleted; the rest stay in the project.";
  }
  if (progress.phase === "backup" && deleteMode === "backupThenDelete") {
    return "Stops after the file being copied now. Nothing is deleted, and the copies made so far aren't a backup.";
  }
  if (progress.phase === "backup") {
    return "Stops after the file being copied now. A stopped backup isn't a backup: the copies made so far stay in the folder you chose.";
  }
  return "Stops after the current file, and files already moved go back into the project if their place is still free. Their copies stay in the recovery folder either way.";
}

/** 0–100, clamped. Falls back to the item count when byte totals are unknown. */
export function mutationProgressPercent(progress: MutationProgress): number {
  const [done, total] = progress.totalBytes > 0
    ? [progress.doneBytes, progress.totalBytes]
    : [progress.doneItems, progress.totalItems];
  if (total <= 0) return 0;
  return Math.max(0, Math.min(100, Math.round((done / total) * 100)));
}

/**
 * The live face of the only two actions that can hold the disk for minutes.
 * Before this, backup and move showed one sentence and then nothing at all —
 * no count, no file, and no way out. The bar answers "is it moving?", the file
 * name answers "on what?", and Stop answers "can I change my mind?".
 */
export function MutationProgressPanel({
  progress,
  onCancel,
  deleteMode = null
}: {
  progress: MutationProgress;
  onCancel: () => void;
  /** Set by the Delete dialog so its steps read "Step 1 of 2" and "Step 2 of 2". */
  deleteMode?: ProgressDeleteMode | null;
}) {
  const { title, reassurance, counts } = mutationProgressCopy(progress, deleteMode);
  const percent = mutationProgressPercent(progress);
  const stopHelp = mutationStopHelp(progress, deleteMode);
  return (
    <div className="mutation-progress" role="status" aria-live="polite">
      <div className="mutation-progress-head">
        <Loader2 className="mutation-progress-spin" size={15} aria-hidden="true" />
        <strong>{title}</strong>
        <span className="mutation-progress-counts">{counts}</span>
        <button
          type="button"
          className="secondary-button compact mutation-progress-stop"
          disabled={progress.cancelling}
          data-help={stopHelp}
          onClick={onCancel}
        >
          <CircleStop size={13} /> {progress.cancelling ? "Stopping…" : "Stop"}
        </button>
      </div>
      <div
        className="mutation-progress-track"
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent}
        aria-label={title}
      >
        <div className="mutation-progress-fill" style={{ width: `${percent}%` }} />
      </div>
      <p className="mutation-progress-current" title={progress.current}>
        {progress.current || "…"}
      </p>
      <p className="mutation-progress-note">{reassurance}</p>
    </div>
  );
}
