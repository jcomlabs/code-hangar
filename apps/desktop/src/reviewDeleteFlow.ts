// Review & clean › Delete: the call order of every mode, with the IPC calls
// injected so the order is tested without a backend (final plan §2 and §6).
//
//   Back up, then delete:      check → pick folder → folder check → one-use
//                              token → backup (purpose "delete") →
//                              check(backupId) → second click → confirm → start
//   Recycle Bin / no backup:   check → confirm → start
//
// The backup this flow makes stays local to the Delete dialog. It never becomes
// Review & clean's "backup for this check" (mutationBackupId) and never looks
// like a move, so the moments after a backup or a move don't fire for it.
// Nothing here picks a mode, ticks a box or presses a button: the dialog calls
// each step only after the person asked for it.

import { backendErrorParagraph, presentBackendError } from "./backendMessage";
import type {
  BackupFolderCheck,
  DeleteCheck,
  DeleteConfirmRequest,
  DeleteGrant,
  DeleteStartRequest,
  DeleteSummary,
  MutationBackupPurpose,
  MutationBackupSummary,
  MutationProgress,
  LinkHoldApprovalCapability,
  OperationPlan,
  RecycleBinDriveFacts,
  ReviewDeleteDrive,
  ReviewDeleteFailedGroup,
  ReviewDeleteFailedReason,
  ReviewDeleteKeptGroup,
  ReviewDeleteKeptReason,
  ReviewDeleteMode,
  UnlistedInclude
} from "./types";
import { formatBytes } from "./ui";

/** The three modes in the order the dialog lists them; the first is the default. */
export const REVIEW_DELETE_MODES: readonly ReviewDeleteMode[] = ["backupThenDelete", "recycleBin", "noBackup"];

/** A backup of this size or more on the project's own drive needs "Back up there anyway". */
export const SAME_DRIVE_ASK_BYTES = 256 * 1024 * 1024;

/** The IPC calls the flow needs, injected so tests can pin their order. */
export interface ReviewDeleteDeps {
  /**
   * `pastLinkHold`: use an existing local approval to check past the list's link hold.
   * `linkHoldApproval`: the one-shot backend capability from the exact check whose warning the
   * person approved; it is never retained for rechecks.
   * `unlisted`: the folders kept as one item the person ticked (node_modules, .git and the like).
   */
  check: (plan: OperationPlan, mode: ReviewDeleteMode, backupId: number | null, pastLinkHold?: boolean, unlisted?: UnlistedInclude, linkHoldApproval?: LinkHoldApprovalCapability) => Promise<DeleteCheck>;
  confirm: (request: DeleteConfirmRequest) => Promise<DeleteGrant>;
  start: (request: DeleteStartRequest) => Promise<DeleteSummary>;
  pickFolder: (title: string) => Promise<string | null>;
  /** `unlistedBytes`: the size of the ticked folders kept as one item, counted in the space needed. */
  backupFolderCheck: (plan: OperationPlan, destination: string, unlistedBytes?: number) => Promise<BackupFolderCheck>;
  /** A just-in-time one-use permission for the backup (enter_mutation_mode). */
  issueBackupToken: () => Promise<string>;
  /** `pastLinkHold`: the backup of a delete past a link hold (it claims the local approval). */
  backupStart: (plan: OperationPlan, destination: string, allowSameVolume: boolean, token: string, pastLinkHold?: boolean, unlisted?: UnlistedInclude) => Promise<MutationBackupSummary>;
  /** Where a check listing ticked folders is (mutation_progress_status); null when nothing runs. */
  checkProgress?: () => Promise<MutationProgress | null>;
  /** Stop that check at its next file (mutation_cancel_current). Nothing from it is kept. */
  stopCheck?: () => Promise<void>;
  /** Open the Recycle Bin's Properties in Windows, so it makes a drive's settings. */
  openRecycleBinSettings?: () => Promise<void>;
}

/** The api calls reviewDeleteDepsFromApi wraps (structural, so this module doesn't import api). */
export interface ReviewDeleteApi {
  mutationDeleteCheck: (plan: OperationPlan, mode: ReviewDeleteMode, backupId?: number | null, pastLinkHold?: boolean, unlisted?: UnlistedInclude, linkHoldApproval?: LinkHoldApprovalCapability) => Promise<DeleteCheck>;
  mutationDeleteConfirm: (request: DeleteConfirmRequest) => Promise<DeleteGrant>;
  mutationDeleteStart: (request: DeleteStartRequest) => Promise<DeleteSummary>;
  pickFolder: (title?: string) => Promise<string | null>;
  mutationBackupFolderCheck: (plan: OperationPlan, destination: string, unlistedBytes?: number) => Promise<BackupFolderCheck>;
  mutationTokenIssue: (action: "enter_mutation_mode") => Promise<{ token: string }>;
  mutationBackupStart: (
    plan: OperationPlan,
    destinationRoot: string,
    level: "minimal" | "standard" | "full",
    allowSameVolume: boolean,
    includeProtected: boolean,
    token: string,
    purpose?: MutationBackupPurpose,
    unlisted?: UnlistedInclude
  ) => Promise<MutationBackupSummary>;
  mutationProgressStatus?: () => Promise<MutationProgress | null>;
  mutationCancelCurrent?: () => Promise<void>;
  recycleBinOpenProperties?: () => Promise<void>;
}

/**
 * The production wiring. The backup never includes private or protected files
 * (they stay in the project) and always says it is for a delete.
 */
/** True when the person ticked any folder kept as one item, or private or protected files. */
export function includesUnlisted(unlisted: UnlistedInclude | null | undefined): unlisted is UnlistedInclude {
  return Boolean(unlisted && (unlisted.rebuildable || unlisted.git || unlisted.caches || unlisted.private || unlisted.protected));
}

export function reviewDeleteDepsFromApi(api: ReviewDeleteApi, level: "minimal" | "standard" | "full" = "standard"): ReviewDeleteDeps {
  return {
    check: (plan, mode, backupId, pastLinkHold, unlisted, linkHoldApproval) => linkHoldApproval
      ? includesUnlisted(unlisted)
        ? api.mutationDeleteCheck(plan, mode, backupId, pastLinkHold === true, unlisted, linkHoldApproval)
        : api.mutationDeleteCheck(plan, mode, backupId, pastLinkHold === true, undefined, linkHoldApproval)
      : includesUnlisted(unlisted)
        ? api.mutationDeleteCheck(plan, mode, backupId, pastLinkHold === true, unlisted)
        : pastLinkHold ? api.mutationDeleteCheck(plan, mode, backupId, true) : api.mutationDeleteCheck(plan, mode, backupId),
    confirm: (request) => api.mutationDeleteConfirm(request),
    start: (request) => api.mutationDeleteStart(request),
    pickFolder: (title) => api.pickFolder(title),
    backupFolderCheck: (plan, destination, unlistedBytes) =>
      unlistedBytes ? api.mutationBackupFolderCheck(plan, destination, unlistedBytes) : api.mutationBackupFolderCheck(plan, destination),
    issueBackupToken: async () => (await api.mutationTokenIssue("enter_mutation_mode")).token,
    backupStart: (plan, destination, allowSameVolume, token, pastLinkHold, unlisted) => includesUnlisted(unlisted)
      ? api.mutationBackupStart(plan, destination, level, allowSameVolume, false, token, pastLinkHold ? "deletePastLinkHold" : "delete", unlisted)
      : api.mutationBackupStart(plan, destination, level, allowSameVolume, false, token, pastLinkHold ? "deletePastLinkHold" : "delete"),
    // The same progress and Stop as a backup's: a check listing ticked folders reports there.
    checkProgress: async () => (api.mutationProgressStatus ? api.mutationProgressStatus() : null),
    stopCheck: async () => {
      await api.mutationCancelCurrent?.();
    },
    openRecycleBinSettings: async () => {
      await api.recycleBinOpenProperties?.();
    }
  };
}

/** What the dialog is told while it runs the flow (see {@link watchedDeps}). */
export interface CheckWatch {
  /** A check listing ticked folders starts (`countsOnly`: before the backup, it counts without reading) or ends. */
  listing: (running: boolean, countsOnly: boolean) => void;
  /** The backup is done and every copy checked: the check that follows only reads. */
  backedUp: () => void;
}

/**
 * The same calls, each forwarded exactly as made, telling `watch` when a check
 * that lists ticked folders kept as one item runs (it can take minutes and
 * shows progress with Stop) and when the backup of Back up, then delete is done.
 */
export function watchedDeps(deps: ReviewDeleteDeps, watch: CheckWatch): ReviewDeleteDeps {
  return {
    ...deps,
    backupStart: async (...args: Parameters<ReviewDeleteDeps["backupStart"]>) => {
      const summary = await deps.backupStart(...args);
      if (summary.verified) watch.backedUp();
      return summary;
    },
    check: async (...args: Parameters<ReviewDeleteDeps["check"]>) => {
      if (!includesUnlisted(args[4])) return deps.check(...args);
      watch.listing(true, args[1] === "backupThenDelete" && args[2] === null);
      try {
        return await deps.check(...args);
      } finally {
        watch.listing(false, false);
      }
    }
  };
}

/**
 * Stop while ticked folders were listed (the backend kept nothing): the dialog
 * goes back to nothing ticked, with the checks it had then that can't be
 * confirmed (the others are checked again, quickly, without those folders).
 */
export function afterStoppedListing(unticked: CachedChecks): { unlisted: UnlistedInclude; checks: CachedChecks } {
  return { unlisted: { rebuildable: false, git: false, caches: false, private: false, protected: false }, checks: checksAfterModeSwitch(unticked) };
}

/**
 * The whole dialog state a Stop leaves behind while ticked folders were being listed: nothing
 * ticked, nothing acknowledged, no expired check, no link hold waiting to be passed, and the
 * backend's own reason in the note. Kept apart from the component so the sequence
 * "press Stop → the backend answers stopped → the dialog is as it was with nothing ticked"
 * is tested as one thing, not as five setState calls.
 */
export function afterStoppedCheck(
  unticked: CachedChecks,
  check: DeleteCheck
): {
  unlisted: UnlistedInclude;
  checks: CachedChecks;
  acknowledged: boolean;
  expired: boolean;
  pastLinkHold: boolean;
  note: string | null;
} {
  const back = afterStoppedListing(unticked);
  return {
    unlisted: back.unlisted,
    checks: back.checks,
    acknowledged: false,
    expired: false,
    pastLinkHold: false,
    note: check.blocker?.message ?? null
  };
}

// ---------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------

export type BackupFolderChoice =
  /** The picker was closed: say nothing. */
  | { kind: "cancelled" }
  | { kind: "refused"; destination: string; message: string }
  /** Same drive and a large backup: ask "Back up there anyway" first. */
  | { kind: "askSameDrive"; destination: string; folder: BackupFolderCheck }
  | { kind: "ready"; destination: string; folder: BackupFolderCheck; allowSameVolume: boolean }
  | { kind: "failed"; message: string };

/**
 * Screen 3: pick a folder, then check it before anything is copied.
 * `unlistedBytes`: the ticked folders kept as one item (their files are backed
 * up too), so the space needed and the same-drive question use the total.
 */
export async function chooseBackupFolder(deps: ReviewDeleteDeps, plan: OperationPlan, unlistedBytes = 0): Promise<BackupFolderChoice> {
  let destination: string | null;
  try {
    destination = await deps.pickFolder("Choose a folder for the backup");
  } catch (error) {
    return { kind: "failed", message: backendErrorParagraph(error, "open the folder picker", { unchanged: "Nothing was copied or deleted." }) };
  }
  if (!destination) return { kind: "cancelled" };
  let folder: BackupFolderCheck;
  try {
    folder = unlistedBytes > 0 ? await deps.backupFolderCheck(plan, destination, unlistedBytes) : await deps.backupFolderCheck(plan, destination);
  } catch (error) {
    return { kind: "failed", message: backendErrorParagraph(error, "check that folder", { unchanged: "Nothing was copied or deleted." }) };
  }
  if (!folder.ok || folder.refusal) {
    return { kind: "refused", destination, message: folder.refusal?.message ?? "Code Hangar can't put the backup in that folder. Pick another folder." };
  }
  if (folder.sameDrive && folder.neededBytes >= SAME_DRIVE_ASK_BYTES) {
    return { kind: "askSameDrive", destination, folder };
  }
  return { kind: "ready", destination, folder, allowSameVolume: folder.sameDrive };
}

export type DeleteBackupOutcome =
  | { kind: "backedUp"; backupId: number; folder: string; check: DeleteCheck }
  | { kind: "stopped"; message: string }
  | { kind: "failed"; message: string };

function isStop(error: unknown) {
  const text = error instanceof Error ? error.message : String(error);
  return text.startsWith("operation cancelled: ") || presentBackendError(error).tone === "stopped";
}

/** After Stop, before the backup copied anything (while the ticked folders were listed or each file checked). */
export const BACKUP_STOPPED_BEFORE_COPYING_LINE = "You stopped the backup before anything was copied. Nothing was copied or deleted.";

/** The backend's stop came before the first copy: there are no partial copies to warn about. */
function stoppedBeforeCopying(error: unknown) {
  const text = error instanceof Error ? error.message : String(error);
  return /before anything was copied/.test(text);
}

/**
 * Screen 4, then the check that binds the backup: token → backup → check. A
 * stopped or failed backup never reaches the check, so it never deletes.
 */
export async function backUpForDelete(
  deps: ReviewDeleteDeps,
  plan: OperationPlan,
  destination: string,
  allowSameVolume: boolean,
  pastLinkHold = false,
  unlisted?: UnlistedInclude
): Promise<DeleteBackupOutcome> {
  const ticked = includesUnlisted(unlisted) ? unlisted : undefined;
  let token: string;
  try {
    token = await deps.issueBackupToken();
  } catch (error) {
    return { kind: "failed", message: backendErrorParagraph(error, "back up", { unchanged: "Nothing was copied or deleted." }) };
  }
  let backup: MutationBackupSummary;
  try {
    backup = ticked
      ? await deps.backupStart(plan, destination, allowSameVolume, token, pastLinkHold, ticked)
      : pastLinkHold ? await deps.backupStart(plan, destination, allowSameVolume, token, true) : await deps.backupStart(plan, destination, allowSameVolume, token);
  } catch (error) {
    if (isStop(error) && stoppedBeforeCopying(error)) {
      return { kind: "stopped", message: BACKUP_STOPPED_BEFORE_COPYING_LINE };
    }
    if (isStop(error)) {
      return { kind: "stopped", message: `You stopped the backup. Nothing was deleted. The copies already made in ${destination} aren't a backup yet, so use an empty folder next time.` };
    }
    return { kind: "failed", message: backendErrorParagraph(error, "back up", { unchanged: "Nothing was deleted." }) };
  }
  if (!backup.verified) {
    return { kind: "failed", message: "The backup finished, but not every copy could be checked, so it doesn't count as a backup. Nothing was deleted." };
  }
  let check: DeleteCheck;
  try {
    check = ticked
      ? await deps.check(plan, "backupThenDelete", backup.backupId, pastLinkHold, ticked)
      : pastLinkHold ? await deps.check(plan, "backupThenDelete", backup.backupId, true) : await deps.check(plan, "backupThenDelete", backup.backupId);
  } catch (error) {
    return { kind: "failed", message: `Your backup is done, but ${backendErrorParagraph(error, "check the files again", { unchanged: "Nothing was deleted." })} Your backup stays in ${destination}.` };
  }
  return { kind: "backedUp", backupId: backup.backupId, folder: check.backup?.folder ?? destination, check };
}

/** Why the delete button of a reviewed check can't be pressed yet, or null. */
export function deleteCheckBlockedReason(check: DeleteCheck | null, acknowledged: boolean): string | null {
  if (!check) return "Code Hangar is still checking the files.";
  if (check.blocker) return check.blocker.message;
  if (check.needsBackup) return "Choose the backup folder first.";
  if (!check.previewId || !check.digest) return "Code Hangar is still checking the files.";
  if (check.ready.files === 0) return "Nothing here can be deleted: every item stays in the project.";
  if (check.mode === "noBackup" && !acknowledged) return "Tick the box above first.";
  return null;
}

export type DeleteRunOutcome =
  | { kind: "done"; summary: DeleteSummary }
  /** Refused before anything was deleted (confirm step, or a check that can't be used).
   *  `reviewGone`: the backend no longer holds this check, so it must be run again. */
  | { kind: "refused"; message: string; reviewGone?: boolean; requiresNewBackup?: boolean }
  /** The start call itself failed: what it did isn't known from here. */
  | { kind: "failed"; message: string; reviewGone?: boolean; requiresNewBackup?: boolean };

type CachedChecks = Partial<Record<ReviewDeleteMode, DeleteCheck>>;

/**
 * The backend holds one reviewed list: the last check made. Picking another
 * way starts a new check, so every cached list that could be confirmed (one
 * with a previewId) is dropped and is checked again when its way is picked.
 */
export function checksAfterModeSwitch(checks: CachedChecks): CachedChecks {
  const kept: CachedChecks = {};
  for (const mode of REVIEW_DELETE_MODES) {
    const check = checks[mode];
    // A backend capability belongs to the exact mode/list the person was
    // looking at. Do not keep it in a cached blocker after a mode switch;
    // returning to that mode must complete a fresh check and generation.
    if (check && !check.previewId && !check.linkHold?.approvalCapability) kept[mode] = check;
  }
  return kept;
}

/** Drop one way's cached check, so it is checked again (after the backend dropped it). */
export function checksWithout(checks: CachedChecks, mode: ReviewDeleteMode): CachedChecks {
  const next = { ...checks };
  delete next[mode];
  return next;
}

/** The backend dropped the reviewed list (older than 5 minutes, or replaced by a newer check). */
export function isReviewGoneError(error: unknown): boolean {
  const text = error instanceof Error ? error.message : String(error);
  return /check is more than 5 minutes old/.test(text);
}

/** These refusals explicitly prove no delete occurred and require a fresh backup. */
export function requiresNewBackupAfterRefusal(error: unknown): boolean {
  const code = presentBackendError(error).code;
  return code === "deleteBackupUnusable"
    || code === "deleteBackupNoLongerCovers"
    || code === "deleteBackupRequired";
}

/**
 * The confirmed delete: exactly one grant for this action, for the count on
 * the button, then start. The count is always the backend's (ready.files).
 */
export async function confirmAndDelete(deps: ReviewDeleteDeps, check: DeleteCheck, acknowledged: boolean): Promise<DeleteRunOutcome> {
  const blocked = deleteCheckBlockedReason(check, acknowledged);
  if (blocked) return { kind: "refused", message: `${blocked} Nothing was deleted.` };
  const previewId = check.previewId as string;
  const digest = check.digest as string;
  let grant: DeleteGrant;
  try {
    grant = await deps.confirm({
      previewId,
      digest,
      mode: check.mode,
      shownCount: check.ready.files,
      acknowledged: check.mode === "noBackup" ? acknowledged : false
    });
  } catch (error) {
    return {
      kind: "refused",
      message: backendErrorParagraph(error, "delete", { unchanged: "Nothing was deleted." }),
      reviewGone: isReviewGoneError(error),
      requiresNewBackup: check.mode === "backupThenDelete" && requiresNewBackupAfterRefusal(error)
    };
  }
  try {
    const summary = await deps.start({ grant: grant.grant, previewId, digest, mode: check.mode });
    return { kind: "done", summary };
  } catch (error) {
    return {
      kind: "failed",
      message: backendErrorParagraph(error, "delete", { next: "Press Check again to see what's still in the project." }),
      reviewGone: isReviewGoneError(error),
      requiresNewBackup: check.mode === "backupThenDelete" && requiresNewBackupAfterRefusal(error)
    };
  }
}

// ---------------------------------------------------------------------------
// Expiry
// ---------------------------------------------------------------------------

/** Milliseconds until the reviewed list stops being valid (0 when already expired, null when it has no expiry). */
export function msUntilCheckExpires(check: DeleteCheck | null, nowMs: number): number | null {
  if (!check?.expiresAt) return null;
  const at = Date.parse(check.expiresAt);
  if (!Number.isFinite(at)) return 0;
  return Math.max(0, at - nowMs);
}

/** After the 5-minute re-check: a line when the number changed, else null. */
export function recheckChangeLine(previous: DeleteCheck, fresh: DeleteCheck): string | null {
  if (fresh.blocker) return null;
  if (previous.ready.files === fresh.ready.files) return null;
  return `The files changed: now ${files(fresh.ready.files)}.`;
}

export const CHECK_EXPIRED_LINE = "This check is more than 5 minutes old. Nothing was deleted.";

/**
 * What the dialog does once a reviewed list is 5 minutes old. A plain list is checked again by
 * itself. A list with ticked folders kept as one item only turns old, with Check again: checking
 * it again lists those folders and reads every file in them twice, which can take minutes (up
 * to 50 GB each time), so it never runs while nobody asked for it.
 */
export function whenCheckExpires(unlisted: UnlistedInclude | null | undefined): "checkAgain" | "markExpired" {
  return includesUnlisted(unlisted) ? "markExpired" : "checkAgain";
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

function files(count: number) {
  return `${count.toLocaleString()} file${count === 1 ? "" : "s"}`;
}

function items(count: number) {
  return `${count.toLocaleString()} item${count === 1 ? "" : "s"}`;
}

/** The reason next to a kept name in "See which". */
export function keptReasonLabel(reason: ReviewDeleteKeptReason): string {
  switch (reason) {
    case "private": return "private file";
    case "protected": return "protected file";
    case "shared": return "shared with another project";
    case "inUse": return "in use by another program";
    case "extraData": return "has hidden extra data";
    case "multiName": return "has more than one name";
    case "changedSinceCheck": return "changed since the check";
    case "tooBigForRecycleBin": return "too big for the Recycle Bin";
    case "pathTooLong": return "path too long for the Recycle Bin";
    case "nameReadDifferently": return "name Windows would read as a different file";
    case "wouldEmptyRecycleBin": return "the Recycle Bin would have to empty older items";
    case "notInBackup": return "not in the backup";
    case "unprovableDrive": return "on a drive Code Hangar can't delete from";
    case "link": return "a link, never followed or deleted";
    case "cloudOnly": return "synced by a cloud service such as OneDrive";
    case "insideLink": return "reached through a link";
    case "linkTarget": return "a link points here";
    case "unreadLink": return "a link Code Hangar couldn't read";
    case "besideUnreadLink": return "a link Code Hangar couldn't read may point here";
    case "codeHangarCopy": return "a Code Hangar backup or recovery copy";
    default: return "stays in the project";
  }
}

/** "3 private files", "2 in use by another program": one part of the kept line. */
export function keptCountPhrase(reason: ReviewDeleteKeptReason, count: number): string {
  const n = count.toLocaleString();
  const s = count === 1 ? "" : "s";
  switch (reason) {
    case "private": return `${n} private file${s}`;
    case "protected": return `${n} protected file${s}`;
    case "shared": return `${n} shared file${s}`;
    case "inUse": return `${n} in use by another program`;
    case "extraData": return `${n} with hidden extra data`;
    case "multiName": return `${n} with more than one name`;
    case "changedSinceCheck": return `${n} changed since the check`;
    case "tooBigForRecycleBin": return `${n} too big for the Recycle Bin`;
    case "pathTooLong": return `${n} with a path too long for the Recycle Bin`;
    case "nameReadDifferently": return `${n} with a name Windows would read as a different file (it ends in a dot or space, or is a name like CON)`;
    case "wouldEmptyRecycleBin": return `${n} that would make Windows empty older items from the Recycle Bin`;
    case "notInBackup": return `${n} not in the backup`;
    case "unprovableDrive": return `${n} on a drive Code Hangar can't delete from`;
    case "link": return `${n} link${s}`;
    case "cloudOnly": return `${n} synced by a cloud service`;
    case "insideLink": return `${n} reached through a link`;
    case "linkTarget": return `${n} file${s} a link points to`;
    case "unreadLink": return `${n} link${s} Code Hangar couldn't read`;
    case "besideUnreadLink": return `${n} file${s} a link Code Hangar couldn't read may point to`;
    case "codeHangarCopy": return `${n} in a backup or recovery folder Code Hangar keeps`;
    default: return `${n} other${s}`;
  }
}


export function keptTotal(kept: ReviewDeleteKeptGroup[]) {
  return kept.reduce((sum, group) => sum + group.count, 0);
}

/**
 * How many links stay: read or not, holding the list or pointing elsewhere. A file kept because
 * a link points to it isn't a link, and in a list a link holds every file is kept that way.
 */
export function keptLinks(kept: ReviewDeleteKeptGroup[]) {
  return kept
    .filter((group) => group.reason === "link" || group.reason === "unreadLink")
    .reduce((sum, group) => sum + group.count, 0);
}

/**
 * "14 items stay where they are: 3 private files, 9 shared files, 2 in use by
 * another program." (dialog) or "… stayed in the project: …" (result). Null
 * when nothing stays.
 */
export function keptLine(kept: ReviewDeleteKeptGroup[], tense: "check" | "result" = "check"): string | null {
  const total = keptTotal(kept);
  if (total === 0) return null;
  const parts = kept.filter((group) => group.count > 0).map((group) => keptCountPhrase(group.reason, group.count));
  const verb = tense === "check"
    ? total === 1 ? "stays where it is" : "stay where they are"
    : "stayed in the project";
  return `${items(total)} ${verb}: ${parts.join(", ")}.`;
}

/** Up to 8 names with their reason, then "…and N more". */
export function keptExamples(kept: ReviewDeleteKeptGroup[]): { rows: { name: string; reason: string }[]; more: number } {
  const rows: { name: string; reason: string }[] = [];
  for (const group of kept) {
    for (const name of group.examples) {
      if (rows.length >= 8) break;
      rows.push({ name, reason: keptReasonLabel(group.reason) });
    }
  }
  return { rows, more: Math.max(0, keptTotal(kept) - rows.length) };
}

function driveLimit(facts: RecycleBinDriveFacts) {
  return facts.limitBytes != null ? ` (limit ${formatBytes(facts.limitBytes)})` : "";
}

/** Why the Recycle Bin can't take this drive's files, or null when it fits. */
export function recycleDriveRefusal(drive: string, facts: RecycleBinDriveFacts): string | null {
  switch (facts.state) {
    case "fits": return null;
    case "tooBig": return `Together these files are bigger than the Recycle Bin on ${drive}${driveLimit(facts)}.`;
    case "off": return `The Recycle Bin is off on ${drive}.`;
    case "removable": return `${drive} is a removable drive, and Windows deletes files there outright.`;
    case "notNtfs": return `${drive} isn't an NTFS drive, so Code Hangar can't check the Recycle Bin.`;
    case "policyOff": return `Windows is set up on this PC not to use the Recycle Bin on ${drive}, so Code Hangar won't send files there.`;
    case "unknownLimit": return `Windows hasn't set up the Recycle Bin's size limit on ${drive} yet, so Code Hangar can't check that these files fit. Open the Recycle Bin settings, press OK there, then Check again.`;
    case "wouldEmptyOlder": return `Sending these would make Windows empty ${facts.olderBytes != null ? `about ${formatBytes(facts.olderBytes)}` : "some"} of older items from your Recycle Bin, so Code Hangar won't send them. Empty the Recycle Bin yourself first, or choose another way.`;
    case "elevated": return "Code Hangar is running as administrator, and the Recycle Bin is only used when it runs normally. Close it and open it again without Run as administrator.";
    case "noSafetyFolder": return `Code Hangar can't make its safety copy on ${drive}, so it won't send files there.`;
    case "notOffered": return "Send to the Recycle Bin isn't available in this version of Code Hangar.";
    default: return `Code Hangar can't use the Recycle Bin on ${drive}.`;
  }
}

export interface RecycleCardState {
  /** The card isn't shown at all (the mode isn't offered in this build). */
  hidden: boolean;
  /** Why the card can't be picked, or null. */
  disabledReason: string | null;
  /** Lines under the card: what fits, and what would stay. */
  lines: string[];
  /** Windows hasn't made a drive's Recycle Bin settings yet: the card offers to open them. */
  settingsMissing: boolean;
}

/**
 * The Recycle Bin card from a check's drive facts. Hidden while any drive says
 * notOffered, or when the check brought no Recycle Bin facts at all.
 */
export function recycleCardState(check: DeleteCheck | null): RecycleCardState {
  const drives = (check?.drives ?? []).filter((drive): drive is ReviewDeleteDrive & { recycleBin: RecycleBinDriveFacts } => Boolean(drive.recycleBin));
  if (!check || drives.length === 0 || drives.some((drive) => drive.recycleBin.state === "notOffered")) {
    return { hidden: true, disabledReason: null, lines: [], settingsMissing: false };
  }
  const refusals = drives
    .map((drive) => recycleDriveRefusal(drive.drive, drive.recycleBin))
    .filter((line): line is string => line !== null);
  const lines = drives
    .filter((drive) => drive.recycleBin.state === "fits")
    .map((drive) => `Fits in the Recycle Bin on ${drive.drive}${driveLimit(drive.recycleBin)}.`);
  const tooBig = check.kept.find((group) => group.reason === "tooBigForRecycleBin")?.count ?? 0;
  if (tooBig > 0) {
    const limited = drives.find((drive) => drive.recycleBin.limitBytes != null);
    const where = limited ? ` on ${limited.drive}${driveLimit(limited.recycleBin)}` : "";
    lines.push(`${items(tooBig)} ${tooBig === 1 ? "is" : "are"} too big for the Recycle Bin${where}, so ${tooBig === 1 ? "it'd" : "they'd"} stay in the project.`);
  }
  // The one refusal the person can fix in a click: Windows makes a drive's Recycle Bin
  // settings once its properties are opened (live walk of 13 Nov 2026: on a new Windows
  // the option stayed off with no way forward).
  const settingsMissing = drives.some((drive) => drive.recycleBin.state === "unknownLimit");
  return { hidden: false, disabledReason: refusals[0] ?? null, lines, settingsMissing };
}

/** "Frees about 2.1 GB on C:" from the drive facts, or null when it frees nothing known. */
export function freesLine(check: DeleteCheck | null): string | null {
  const freed = (check?.drives ?? []).filter((drive) => drive.freedBytes > 0);
  if (freed.length === 0) return null;
  return `Frees about ${freed.map((drive) => `${formatBytes(drive.freedBytes)} on ${drive.drive}`).join(" and ")}`;
}

/** Screen 2's summary line: "1,240 files in 86 folders · 2.1 GB · C:\Projects\Payments API". */
export function deleteSummaryLine(check: DeleteCheck, path: string): string {
  const folders = check.ready.folders > 0 ? ` in ${check.ready.folders.toLocaleString()} folder${check.ready.folders === 1 ? "" : "s"}` : "";
  return `${files(check.ready.files)}${folders} · ${formatBytes(check.ready.bytes)} · ${path}`;
}

/** Screen 2's title. */
export function deleteDialogTitle(target: { name: string; kind: "project" | "folder" | "file" }): string {
  return target.kind === "file" ? `Delete ${target.name}?` : `Delete files from ${target.name}?`;
}

/** The primary button of each mode, always with the backend's count. */
export function deleteButtonLabel(mode: ReviewDeleteMode, check: DeleteCheck | null, afterBackup = false): string {
  const count = check ? files(check.ready.files) : "files";
  if (mode === "backupThenDelete") return afterBackup ? `Delete ${count}` : "Choose backup folder…";
  if (mode === "recycleBin") return `Send ${count} to the Recycle Bin`;
  return `Delete ${count} permanently`;
}

/** "This folder is on C:, the same drive as the project…" (Screen 3). */
export function sameDriveWarning(drive: string): string {
  return `This folder is on ${drive}, the same drive as the project. The backup would use the space you want to free, and one drive failure would lose both copies. Pick a folder on another drive, or use Send to the Recycle Bin or Delete permanently.`;
}

/** Screen 5, the second click after the backup. */
export function afterBackupLines(check: DeleteCheck, folder: string): { title: string; body: string; changed: string | null } {
  const changed = check.kept.find((group) => group.reason === "notInBackup" || group.reason === "changedSinceCheck");
  const changedCount = check.kept
    .filter((group) => group.reason === "notInBackup" || group.reason === "changedSinceCheck")
    .reduce((sum, group) => sum + group.count, 0);
  const all = keptTotal(check.kept) === 0 ? "All " : "";
  return {
    title: "Backup done: every copy checked.",
    body: `${all}${files(check.ready.files)} ${check.ready.files === 1 ? "is" : "are"} backed up in ${folder}. Delete them from the project now? Your backup stays until you delete it in Recovery.`,
    changed: changed ? `${files(changedCount)} changed during the backup, so ${changedCount === 1 ? "it stays" : "they stay"} in the project.` : null
  };
}

/** "Nothing was deleted. Your backup stays in …" after Keep the files. */
export function keepFilesNote(folder: string): string {
  return `Nothing was deleted. Your backup stays in ${folder}.`;
}

/** Plain words for a failed group ("in use by another program"). */
export function failedReasonLabel(reason: ReviewDeleteFailedReason): string {
  switch (reason) {
    case "inUse": return "in use by another program";
    case "accessDenied": return "Windows wouldn't let Code Hangar delete them";
    case "pathTooLong": return "the path is too long";
    default: return "something went wrong";
  }
}

export function failedTotal(failed: ReviewDeleteFailedGroup[]) {
  return failed.reduce((sum, group) => sum + group.count, 0);
}

// ---------------------------------------------------------------------------
// Screen 7: the result card in the Free up space panel
// ---------------------------------------------------------------------------

export interface ReviewDeleteResultContext {
  /** The project, folder or file the check was about ("Payments API"). */
  targetName: string;
  /** What was checked; "project folder" is said only for a project. Missing means a project. */
  targetKind?: "project" | "folder" | "file";
  /** The count the person confirmed: files for a delete, items for the Recycle Bin. */
  reviewedFiles: number;
  reviewedItems?: number;
  /** backupThenDelete: where the backup is, when the summary doesn't say. */
  backupFolder?: string | null;
  /** Set when a waiting "Remove project" finished after this delete ("your AI apps and Code Hangar"). */
  removedFrom?: string | null;
}

export type ReviewDeleteResultAction = "openBackupFolder" | "openRecycleBin" | "checkAgain" | "removeFromCodeHangar";

export interface ReviewDeleteOutcome {
  tone: "done" | "stopped" | "unknown";
  title: string;
  lines: string[];
  actions: ReviewDeleteResultAction[];
  /** Space freed across every drive; 0 when nothing was freed (or not known). */
  freedBytes: number;
}

function freedOn(summary: DeleteSummary): string | null {
  const freed = summary.freedByDrive.filter((drive) => drive.freedBytes > 0);
  if (freed.length === 0) return null;
  return `About ${freed.map((drive) => `${formatBytes(drive.freedBytes)} freed on ${drive.drive}`).join(" and ")}.`;
}

/** What a finished, stopped or unknown delete did, in the words of Screen 7. */
export function reviewDeleteOutcome(summary: DeleteSummary, context: ReviewDeleteResultContext): ReviewDeleteOutcome {
  const name = context.targetName;
  const backupFolder = summary.backup?.folder ?? context.backupFolder ?? null;
  if (summary.outcomeUnknown) {
    return {
      tone: "unknown",
      title: "Code Hangar can't confirm how the delete ended.",
      lines: ["Don't start it again. File actions are paused until the check finishes."],
      actions: [],
      freedBytes: 0
    };
  }
  const lines: string[] = [];
  const actions: ReviewDeleteResultAction[] = [];
  let tone: ReviewDeleteOutcome["tone"] = "done";
  let title: string;
  const recycleItems = summary.recycleItems ?? 0;
  if (summary.putBack) {
    tone = "stopped";
    title = `Windows deleted ${summary.putBack.item} instead of sending it to the Recycle Bin, so Code Hangar put its files back in the project and stopped.`;
    lines.push(`${items(recycleItems)} ${recycleItems === 1 ? "was" : "were"} sent before that.`);
  } else if (summary.stopped) {
    tone = "stopped";
    if (summary.mode === "recycleBin") {
      const left = Math.max(0, (context.reviewedItems ?? context.reviewedFiles) - recycleItems);
      title = `You stopped it. ${items(recycleItems)} ${recycleItems === 1 ? "is" : "are"} in the Recycle Bin. ${left.toLocaleString()} ${left === 1 ? "is" : "are"} still in the project.`;
    } else {
      const left = Math.max(0, context.reviewedFiles - summary.doneFiles);
      const done = `${files(summary.doneFiles)} ${summary.doneFiles === 1 ? "was" : "were"} deleted`;
      title = summary.mode === "backupThenDelete"
        ? `You stopped the delete. ${done}; your backup has them. ${left.toLocaleString()} ${left === 1 ? "is" : "are"} still in the project.`
        : `You stopped the delete. ${done} for good. ${left.toLocaleString()} ${left === 1 ? "is" : "are"} still in the project.`;
    }
  } else if (summary.mode === "backupThenDelete") {
    title = `Deleted ${files(summary.doneFiles)} from ${name}.`;
    if (backupFolder) lines.push(`Your backup is in ${backupFolder}, every copy checked.`);
    const freed = freedOn(summary);
    if (freed) lines.push(freed);
  } else if (summary.mode === "recycleBin") {
    title = `Sent ${files(summary.doneFiles)} to the Recycle Bin (${items(recycleItems)}).`;
    lines.push("You can restore them from the Recycle Bin until it's emptied. The space is freed when it's emptied.");
  } else {
    title = `Deleted ${files(summary.doneFiles)} permanently from ${name}.`;
    const freed = freedOn(summary);
    if (freed) lines.push(freed);
  }
  const kept = keptLine(summary.kept, "result");
  if (kept) lines.push(kept);
  const notReached = summary.notReached ?? 0;
  if (notReached > 0 && !summary.stopped) {
    // Code Hangar's own stop (a put-back, a change, a full Recycle Bin).
    if (tone === "done") tone = "stopped";
    lines.push(`Code Hangar stopped before ${files(notReached)}, so ${notReached === 1 ? "it's" : "they're"} still in the project. Press Check again to try again.`);
  }
  const unreviewed = summary.unreviewedSent;
  if (summary.mode === "recycleBin" && unreviewed && unreviewed.count > 0) {
    tone = "stopped";
    const names = unreviewed.examples.length > 0 ? ` (${unreviewed.examples.join(", ")}${unreviewed.count > unreviewed.examples.length ? ", …" : ""})` : "";
    lines.push(`Windows also sent ${items(unreviewed.count)} that ${unreviewed.count === 1 ? "wasn't" : "weren't"} in the checked list${names}, so Code Hangar stopped. ${unreviewed.count === 1 ? "It's" : "They're"} in the Recycle Bin: you can restore ${unreviewed.count === 1 ? "it" : "them"} from there.`);
  }
  const failedCount = failedTotal(summary.failed);
  if (failedCount > 0) {
    const reasons = summary.failed.filter((group) => group.count > 0).map((group) => failedReasonLabel(group.reason)).join("; ");
    const verb = summary.mode === "recycleBin" ? "send" : "delete";
    const inUse = summary.failed.some((group) => group.reason === "inUse" && group.count > 0);
    lines.push(`Couldn't ${verb} ${files(failedCount)}${summary.mode === "recycleBin" ? " to the Recycle Bin" : ""}: ${reasons}. ${failedCount === 1 ? "It's" : "They're"} still in the project. ${inUse ? "Close that program, press Check again and " : "Press Check again and "}${verb} again.`);
  }
  if (summary.folderEmpty) {
    // "Removed" only when the backend proved the folder's path is gone.
    const isProject = (context.targetKind ?? "project") === "project";
    const removed = summary.folderRemoved === true;
    if (context.removedFrom) {
      lines.push(`${name} is removed from ${context.removedFrom}.`);
    } else if (isProject) {
      lines.push(removed
        ? `The project folder is now empty and was removed. ${name} stays in your list as Folder not found.`
        : "The project folder is now empty.");
      actions.push("removeFromCodeHangar");
    } else {
      lines.push(removed ? "The folder is now empty and was removed." : "The folder is now empty.");
    }
  }
  if (summary.mode === "backupThenDelete" && summary.backup) actions.push("openBackupFolder");
  if (summary.mode === "recycleBin" && recycleItems > 0) actions.push("openRecycleBin");
  actions.push("checkAgain");
  const freedBytes = summary.freedByDrive.reduce((sum, drive) => sum + Math.max(0, drive.freedBytes), 0);
  return { tone, title, lines, actions, freedBytes };
}
