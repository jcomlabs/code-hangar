// What the interrupted-delete dialog says. Only that lazy dialog uses it, so
// it lives apart from interactionFeedback.ts (which the app shell loads at
// start); the shell's own "Decide later" line stays there.
import type { ReviewDeleteOperationKind } from "./types";

/**
 * Screen 9: the notice at start-up after a Review & clean delete was
 * interrupted. It never says "undid" or offers to finish the delete: Code
 * Hangar won't delete any more or bring deleted files back.
 */
export function interruptedDeleteNotice(
  kind: ReviewDeleteOperationKind,
  targetName: string,
  progress?: { done: number; total: number } | null
): { title: string; body: string; checkLabel: string; laterLabel: string } {
  if (kind === "recycle") {
    return {
      title: "An earlier Recycle Bin action didn't finish.",
      body: `Code Hangar was stopped while sending files from ${targetName} to the Recycle Bin. It won't send any more.`,
      checkLabel: "Check where the files are",
      laterLabel: "Decide later"
    };
  }
  const counted = progress && progress.total > 0
    ? ` (${progress.done.toLocaleString()} of ${progress.total.toLocaleString()} done${kind === "delete_after_backup" ? "; your backup has them" : ""})`
    : kind === "delete_after_backup" ? " (your backup has them)" : "";
  return {
    title: "An earlier delete didn't finish.",
    body: `Code Hangar was stopped while deleting files from ${targetName}${counted}. It won't delete any more or bring deleted files back.`,
    checkLabel: "Check what was deleted",
    laterLabel: "Decide later"
  };
}
