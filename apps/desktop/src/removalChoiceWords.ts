// What the Remove project dialogs and Review & clean say and decide about a
// removal. They live apart from removeProjectDialog.ts, which the app shell
// loads at start, so they ship with those lazy views.
import type { DeleteSummary } from "./types";
import { unkeepableCount, type ListRemovalChoice, type ProjectRemovalResult, type RemovalNotesState, type RemoveProjectSelection } from "./removeProjectDialog";

/** Nothing to count: no project entry, or no way to ask. */
export const NO_REMOVAL_NOTES: RemovalNotesState = {
  status: "ready",
  summary: { notesAndComments: 0, reviewHistory: false, exampleProject: false }
};

/** "1 note or comment" / "3 notes and comments". */
export function notesAndCommentsCount(count: number) {
  return count === 1 ? "1 note or comment" : `${count.toLocaleString()} notes and comments`;
}

/** Keep or delete is offered only when there is something to keep that can come back. */
export function offersNotesChoice(state: RemovalNotesState) {
  if (state.status === "failed") return true;
  return state.status === "ready" && state.summary.notesAndComments > 0 && !state.summary.exampleProject;
}

/** The first line of the notes section: how many there are, or why there's no choice. */
export function removedNotesIntro(state: RemovalNotesState) {
  if (state.status === "loading") return "Counting your notes and comments on it…";
  if (state.status === "failed") return "Code Hangar couldn't count your notes and comments on it. Choose what happens to any it has.";
  const { notesAndComments, exampleProject } = state.summary;
  const unkeepable = state.summary.unkeepableNotes ?? 0;
  if (notesAndComments === 0 && unkeepable === 0) return "It has no notes or comments.";
  if (exampleProject) return `It has ${notesAndCommentsCount(notesAndComments + unkeepable)}. They're deleted with it, because an example project can't be added again.`;
  if (notesAndComments === 0) return `It has ${unkeepableCount(unkeepable)}. ${unkeepable === 1 ? "It's" : "They're"} erased with it, because ${unkeepable === 1 ? "it has" : "they have"} no place to come back to.`;
  if (unkeepable > 0) return `It has ${notesAndCommentsCount(notesAndComments)}, plus ${unkeepableCount(unkeepable)} that can't be kept. Keep them or delete them:`;
  return `It has ${notesAndCommentsCount(notesAndComments)}. Keep them or delete them:`;
}

/** Review marks can't be kept: say so whenever some may exist. */
export function removedReviewLine(state: RemovalNotesState) {
  if (state.status === "failed") return "Any review marks, and what was saved from earlier reviews, are erased either way.";
  if (state.status === "ready" && state.summary.reviewHistory) return "Either way, its review marks and what was saved from earlier reviews are erased.";
  return null;
}

/** The choice actually sent: nothing to keep means nothing is erased; example projects can't keep notes. */
export function effectiveListRemovalChoice(state: RemovalNotesState, keepNotes: boolean): ListRemovalChoice {
  if (state.status === "failed") return { keepNotes, notesCount: null };
  if (state.status === "loading") return { keepNotes: true, notesCount: null };
  const { notesAndComments, exampleProject } = state.summary;
  const unkeepable = state.summary.unkeepableNotes ?? 0;
  const lost = unkeepable > 0 ? { unkeepableCount: unkeepable } : {};
  if (notesAndComments === 0) return { keepNotes: true, notesCount: 0, ...lost };
  return { keepNotes: exampleProject ? false : keepNotes, notesCount: notesAndComments, ...lost };
}

/**
 * What this removal erases for good, as a checkbox the person must tick, or
 * null when nothing is erased for good (notes kept and no review marks).
 * `filesStay: false` drops the files promise, for a removal that also moves
 * the project's files to a recovery folder.
 */
export function listRemovalAcknowledgement(state: RemovalNotesState, keepNotes: boolean, { filesStay = true }: { filesStay?: boolean } = {}) {
  if (state.status === "loading") return null;
  const choice = effectiveListRemovalChoice(state, keepNotes);
  const notesErased = !choice.keepNotes && choice.notesCount !== 0;
  const reviewErased = state.status === "failed" || state.summary.reviewHistory;
  const files = filesStay ? " Its folder and files stay on my PC." : "";
  // Comments outside its folder can't be kept, so Keep still erases them.
  const unkeepable = state.status === "ready" ? state.summary.unkeepableNotes ?? 0 : 0;
  if (!notesErased && unkeepable > 0) {
    return `I understand ${unkeepableCount(unkeepable)}${reviewErased ? ", its review marks and what was saved from earlier reviews" : ""} will be erased for good.${files}`;
  }
  if (notesErased && reviewErased) return `I understand its notes and comments, review marks and what was saved from earlier reviews will be erased for good.${files}`;
  if (notesErased) return `I understand its notes and comments will be erased for good.${files}`;
  if (reviewErased) return `I understand its review marks and what was saved from earlier reviews will be erased for good.${files}`;
  return null;
}

/** True while a list removal the person asked for has not happened yet. */
export function removalResultNeedsFinish(result: Pick<ProjectRemovalResult, "apps" | "hangar">) {
  return result.apps === "waiting" || result.apps === "failed" || result.hangar === "waiting" || result.hangar === "failed";
}

/**
 * After Review & clean's Delete: the project may leave the lists only when its
 * folder ended up empty and was removed, the person didn't stop, nothing failed,
 * Windows put nothing back and the outcome is known. Anything else keeps it listed.
 */
export function canFinishProjectRemovalAfterDelete(
  summary: Pick<DeleteSummary, "folderEmpty" | "stopped" | "outcomeUnknown" | "failed" | "putBack">
) {
  return summary.folderEmpty
    && !summary.stopped
    && !summary.outcomeUnknown
    && !summary.putBack
    && summary.failed.every((group) => group.count === 0);
}

export function removeProjectActionLabel(selection: RemoveProjectSelection) {
  if (selection.fromDisk) return "Continue to Review & clean";
  if (selection.fromApps && selection.fromHangar) return "Remove from apps & Code Hangar";
  if (selection.fromApps) return "Remove from AI apps";
  if (selection.fromHangar) return "Remove from Code Hangar";
  return "Choose what to remove";
}
