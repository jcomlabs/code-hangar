import type { MutationMoveSummary, ReviewDeleteOperationKind } from "./types";
import { formatBytes } from "./ui";

export function pinSuccessMessage(label: string, pinned: boolean): string {
  return pinned
    ? `${label} pinned for quick access.`
    : `${label} removed from Pinned.`;
}

export function pinFailureMessage(label: string, pinned: boolean, reason: unknown): string {
  const detail = reason instanceof Error ? reason.message : String(reason);
  return pinned
    ? `Couldn't pin ${label}: ${detail}`
    : `Couldn't unpin ${label}: ${detail}`;
}

export function scanRootToggleMessage(path: string, enabled: boolean): string {
  return enabled
    ? `${path} is active again. Future scans include it.`
    : `${path} is paused. Future scans skip it, and what Code Hangar already found stays.`;
}

export function scanRootToggleFailureMessage(path: string, enabled: boolean, reason: unknown): string {
  const detail = reason instanceof Error ? reason.message : String(reason);
  return `Couldn't ${enabled ? "resume" : "pause"} scanning ${path}: ${detail}`;
}

export function postActionHoverHelp(pointerInitiated: boolean, underlyingHelp?: string | null): string | null {
  if (!pointerInitiated) return null;
  const value = underlyingHelp?.trim();
  return value ? value : null;
}

function files(count: number) {
  return `${count.toLocaleString()} file${count === 1 ? "" : "s"}`;
}

/**
 * What a finished or stopped move did, split into a headline and the detail
 * under it, so the Review & clean banner and the message line say the same
 * thing. A stop is never reported as a finished move: the files it had
 * already moved are copied back into the project AND their copies stay in the
 * recovery folder, so nothing is given up.
 */
export function mutationMoveOutcome(result: MutationMoveSummary): { stopped: boolean; title: string; detail: string } {
  if (result.cancelled) {
    const untouched = result.notReached ?? 0;
    const returned = result.returnedToOrigin ?? 0;
    const failedReturn = result.returnFailed ?? 0;
    // `failed` counts two different things: files that couldn't be moved at
    // all, and files whose held copy was made but whose original couldn't be
    // removed (the entry has a stored copy and a reason). The second kind is
    // in BOTH places, and its return is also counted as blocked, because its
    // own original occupies the place it would go back to.
    const keptInBoth = (result.entries ?? []).filter(
      (entry) => entry.outcome !== "Failed" && Boolean(entry.storedPath) && Boolean(entry.detail)
    ).length;
    const couldNotMove = Math.max(0, result.failed - keptInBoth);
    const blocked = Math.max(0, (result.returnBlocked ?? 0) - keptInBoth);
    const protectedLeft = result.skipped;
    const parts: string[] = [];
    if (returned > 0) {
      parts.push(`${files(returned)} ${returned === 1 ? "is" : "are"} back in the project, and ${returned === 1 ? "its copy stays" : "their copies stay"} in the recovery folder too.`);
    }
    if (blocked > 0) {
      parts.push(`${blocked.toLocaleString()} stayed in the recovery folder because something already occupies the original place; nothing there was overwritten.`);
    }
    if (failedReturn > 0) {
      parts.push(`${failedReturn.toLocaleString()} couldn't be put back, and ${failedReturn === 1 ? "its copy in the recovery folder is" : "their copies in the recovery folder are"} exactly as the move left ${failedReturn === 1 ? "it" : "them"}.`);
    }
    if (couldNotMove > 0) {
      parts.push(`${couldNotMove.toLocaleString()} couldn't be moved before you stopped and ${couldNotMove === 1 ? "is" : "are"} still in the project.`);
    }
    if (keptInBoth > 0) {
      parts.push(`${keptInBoth.toLocaleString()} ${keptInBoth === 1 ? "was" : "were"} copied to the recovery folder but couldn't be removed from the project, so ${keptInBoth === 1 ? "it is" : "they are"} in both places.`);
    }
    if (protectedLeft > 0) {
      parts.push(`${files(protectedLeft)} ${protectedLeft === 1 ? "is" : "are"} protected and stayed in the project, as always.`);
    }
    if (untouched > 0) {
      parts.push(`${files(untouched)} ${untouched === 1 ? "was" : "were"} never touched.`);
    }
    parts.push("Nothing was lost: every file still exists, and the copies stay in Recovery until you decide.");
    return { stopped: true, title: "You stopped the move", detail: parts.join(" ") };
  }
  const parts: string[] = [];
  const notMoved = result.skipped + result.failed;
  if (notMoved > 0) {
    parts.push(`${notMoved.toLocaleString()} couldn't be moved and ${notMoved === 1 ? "is" : "are"} still in the project.`);
  }
  if (result.removedDirs > 0) {
    parts.push(`${result.removedDirs.toLocaleString()} empty folder${result.removedDirs === 1 ? " was" : "s were"} removed from the project.`);
  }
  if (result.removedLinks > 0) {
    parts.push(`${result.removedLinks.toLocaleString()} link${result.removedLinks === 1 ? " was" : "s were"} removed without following ${result.removedLinks === 1 ? "it" : "them"}; links Code Hangar can't handle stay where they are.`);
  }
  parts.push("The files still use space in the recovery folder until you delete them permanently in Recovery. Your backup is kept separately.");
  if (result.spaceRecovered > 0) {
    parts.push(`About ${formatBytes(result.spaceRecovered)} left the project's drive. That's what Code Hangar recorded, not a new measurement of free space.`);
  } else if (result.moved > 0) {
    parts.push("The recovery folder is on the same drive, so no space is freed there yet.");
  }
  return { stopped: false, title: `Moved ${files(result.moved)} to the recovery folder`, detail: parts.join(" ") };
}

export function mutationMoveCompletionMessage(result: MutationMoveSummary): string {
  const outcome = mutationMoveOutcome(result);
  return `${outcome.title}. ${outcome.detail}`;
}

/** The interrupted-delete notice, after "Check what was deleted" / "Check where the files are". */
export function interruptedDeleteChecked(
  kind: ReviewDeleteOperationKind,
  counts: { deleted?: number; stillInProject: number; inRecycleBin?: number; putBackItems?: number }
): string {
  const still = `${counts.stillInProject.toLocaleString()} ${counts.stillInProject === 1 ? "is" : "are"} still in the project`;
  if (kind === "recycle") {
    const sent = counts.inRecycleBin ?? 0;
    const putBack = counts.putBackItems ?? 0;
    return `Checked: ${sent.toLocaleString()} item${sent === 1 ? " is" : "s are"} in the Recycle Bin, ${still}.${putBack > 0 ? ` Windows had deleted ${putBack.toLocaleString()} item${putBack === 1 ? "" : "s"}, so Code Hangar put ${putBack === 1 ? "its" : "their"} files back.` : ""}`;
  }
  const deleted = counts.deleted ?? 0;
  return `Checked: ${files(deleted)} ${deleted === 1 ? "was" : "were"} deleted and ${still}. Nothing else changed.`;
}

/** The interrupted-delete notice's "Decide later". */
export const INTERRUPTED_DELETE_LATER = "Nothing changes now. Backup, move, restore and delete stay off until you decide.";

/** The drive letter of a Windows path ("C:"), or null when the path has none (UNC, WSL). */
function driveOf(path: string | null | undefined): string | null {
  const match = /^(?:\\\\\?\\)?([A-Za-z]):/.exec(String(path ?? "").trim());
  return match ? `${match[1].toUpperCase()}:` : null;
}

/**
 * What moving to this recovery folder does to free space. Code Hangar only
 * moves files within one drive: a move is a rename that frees nothing until a
 * permanent delete. A recovery folder on another drive is refused before this
 * confirmation (`mutationRecoveryFolderCheck`, hangar-api
 * `ensure_recovery_folder_on_source_drive`), because the backup can't bring
 * back the Windows details a copy to another drive would lose. So two
 * different letters here are two names for the same drive, never a move that
 * frees space.
 */
export function moveDriveConsequence(sourcePath: string, destination: string): string {
  const from = driveOf(sourcePath);
  const to = driveOf(destination);
  if (from && to && from === to) {
    return `The recovery folder is on the same drive (${from}), so this frees no space yet. Space is freed only when you delete the files permanently in Recovery.`;
  }
  return "Code Hangar moves files only within one drive, so this frees no space yet. Space is freed only when you delete the files permanently in Recovery.";
}

export interface MoveConfirmationInput {
  sourcePath: string;
  destination: string;
  backupId: number;
  /** Files to back up and move, when the check reported them. */
  fileCount: number | null;
  fileBytes: number | null;
  retainedCount: number;
  /** What stays, by kind ("1 folder kept as one item"); retainedItemsPhrase of the check's counts. */
  retainedWords?: string;
  /** A "Remove project" that finishes after this move, if any. */
  removal?: { name: string; apps: string[]; fromApps: boolean; fromHangar: boolean } | null;
}

/** The move confirmation: what happens, what stays, what it costs, how to undo it. */
export function moveConfirmation(input: MoveConfirmationInput): { message: string; confirmLabel: string } {
  const count = input.fileCount;
  const title = count != null
    ? `Move ${files(count)} to the recovery folder?`
    : "Move the checked files to the recovery folder?";
  const lines = [
    title,
    "",
    `From: ${input.sourcePath}`,
    `To: ${input.destination}`,
    `Backup: #${input.backupId}`,
    ""
  ];
  if (input.retainedCount > 0) {
    const what = input.retainedWords ?? `${input.retainedCount.toLocaleString()} shared or excluded item${input.retainedCount === 1 ? "" : "s"}`;
    lines.push(`${what} stay${input.retainedCount === 1 ? "s" : ""} where ${input.retainedCount === 1 ? "it is" : "they are"}, so the project folder stays too.`);
  }
  lines.push("Nothing is deleted, and you can restore everything from Recovery. The files keep using space in the recovery folder.");
  lines.push(moveDriveConsequence(input.sourcePath, input.destination));
  const removal = input.removal;
  if (removal && (removal.fromApps || removal.fromHangar)) {
    const places = [
      removal.fromApps ? (removal.apps.length ? removal.apps.join(", ") : "its AI apps") : null,
      removal.fromHangar ? "Code Hangar" : null
    ].filter((place): place is string => Boolean(place)).join(" and ");
    lines.push("", `If every file moves and the folder ends up empty, ${removal.name} is then also removed from ${places}. Otherwise it stays listed.`);
  }
  return {
    message: lines.join("\n"),
    confirmLabel: count != null ? `Move ${files(count)}` : "Move files"
  };
}

/** The warning before a backup that will copy private or protected files, or that found links. */
export function backupDisclosure(protectedPaths: string[], linkPaths: string[]): { message: string; confirmLabel: string; acknowledgeLabel: string } {
  const sample = (list: string[]) => list.slice(0, 8).map((path) => `  ${path}`).join("\n") + (list.length > 8 ? `\n  …and ${(list.length - 8).toLocaleString()} more` : "");
  const parts: string[] = [];
  if (protectedPaths.length > 0) {
    parts.push(`This backup will include ${files(protectedPaths.length)} that ${protectedPaths.length === 1 ? "is" : "are"} private or protected (like passwords or keys). Anyone who can open the backup folder can read ${protectedPaths.length === 1 ? "it" : "them"}:\n${sample(protectedPaths)}`);
  }
  if (linkPaths.length > 0) {
    parts.push(`Code Hangar also found ${linkPaths.length.toLocaleString()} link${linkPaths.length === 1 ? "" : "s"} (junctions or symlinks). It never follows them, but they may stop the move later:\n${sample(linkPaths)}`);
  }
  parts.push("Your originals stay where they are. Nothing is moved or deleted in this step.");
  return {
    message: parts.join("\n\n"),
    confirmLabel: protectedPaths.length > 0 ? "Include them and back up" : "Back up",
    acknowledgeLabel: protectedPaths.length > 0
      ? "I understand the backup folder will contain these private files."
      : "I understand these links may stop the move later."
  };
}
