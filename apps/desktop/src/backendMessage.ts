/**
 * Plain-language presenter for text that comes back from Code Hangar's Rust
 * backend: command errors, errors kept in Past actions, and a few status
 * messages.
 *
 * Rust owns the facts; this module owns the words the person reads. Each rule
 * restates one family of real backend messages without changing what it
 * claims. Old wording is matched on purpose: messages saved by earlier
 * versions (Past actions, permanent-delete items, scan issues) keep their old
 * text on the person's PC. Anything this module doesn't recognise falls
 * through to the backend's own words, and the untouched raw text is always
 * kept in `technical` for the "Technical details" toggle.
 *
 * Contracts: the `operation cancelled: ` prefix and the `Cancelled` sentinel
 * are only read here, never produced. This module also ships in the Local
 * edition, so it must never contain the Connector edition's marker phrases
 * (see scripts/check-frontend-edition.mjs and base-ai-cleanliness.test.ts).
 */

import { displayLocalPath } from "./ui";

/** How the message should feel. A stop the person chose is never a failure. */
export type BackendMessageTone = "info" | "stopped" | "refused" | "failed" | "unknownOutcome";

export interface BackendMessageContext {
  /**
   * What the person tried, as a verb phrase that completes "Couldn't …", for
   * example "back up", "move the files", "restore this file" or "save".
   * Used only for refusals and failures.
   */
  action?: string;
}

export interface BackendMessage {
  /** Stable id of the rule that matched, or "unknown" when none did. */
  code: string;
  tone: BackendMessageTone;
  /** What happened, in one sentence. */
  headline: string;
  /** What it means and what didn't change. */
  detail: string | null;
  /** What to do next. */
  nextStep: string | null;
  /**
   * The plain reason on its own, as a clause that completes "Couldn't
   * {action}: …" (no final full stop). Callers that add their own sentences
   * around a failure use it instead of the backend's raw text. For text no rule
   * recognises it is the backend's first sentence, with Windows error codes
   * read as plain words.
   */
  reason: string;
  /** The backend text exactly as received. */
  technical: string;
}

interface Presentation {
  /** Clause that completes "Couldn't {action}: …". Capitalised, it is also the headline. */
  reason: string;
  /** Headline to use instead of the capitalised reason. */
  headline?: string;
  /**
   * The action this text is about ("back up", "restore"…), used for the
   * "Couldn't …" headline when the caller names none.
   */
  action?: string;
  detail?: string | null;
  nextStep?: string | null;
}

interface Rule {
  code: string;
  tone: BackendMessageTone;
  pattern: RegExp;
  /** Keep the headline even when an action is given (the action partly succeeded). */
  ignoreAction?: boolean;
  present: (match: RegExpMatchArray) => Presentation;
}

const UNKNOWN_OUTCOME_NEXT = "Don't start it again.";
const NOTHING_BACKED_UP_OR_MOVED = "Nothing was backed up or moved.";
const NO_BACKUP_RECORDED = "No backup was recorded.";
const ORIGINALS_STAY = "Your originals stay where they are.";
const PARTIAL_COPIES = "Any files already copied are partial copies, not a backup.";
const COPIES_NOT_A_BACKUP = "Any files already copied aren't a backup.";
const NEVER_OVERWRITES = "Code Hangar never overwrites a file that's already there.";
const LEFT_IN_RECOVERY = "Files that weren't deleted stay in the recovery folder.";
const CHECK_AGAIN_THEN_BACK_UP = "Press Check again, then back up again.";
const SOME_MAY_HAVE_MOVED = "Some files may already be in the recovery folder.";
const SEE_WHAT_MOVED = "Open Recovery to see which files moved.";
const RESTART_CHECKS_UNFINISHED = "Restart Code Hangar. It checks for unfinished actions when it starts.";
const CHECK_WHAT_IS_LEFT = "Check Recovery to see what's left.";
/** After a save that wrote the file but hit a problem afterwards (edit_snapshot.rs). */
const PREVIOUS_VERSION_KEPT = "The previous version is still kept, so you can restore it from Previous versions.";

// ---------------------------------------------------------------------------
// Small text helpers

function capitalise(text: string): string {
  return text.length === 0 ? text : text[0].toUpperCase() + text.slice(1);
}

function sentence(text: string): string {
  const trimmed = text.trim();
  if (trimmed.length === 0) return trimmed;
  return /[.!?…]$/.test(trimmed) ? trimmed : `${trimmed}.`;
}

function withoutFinalStop(text: string): string {
  return text.trim().replace(/\.+$/, "");
}

function plural(count: number, singular: string, pluralForm: string): string {
  return `${count.toLocaleString("en-US")} ${count === 1 ? singular : pluralForm}`;
}

/** Sizes the way Windows Explorer writes them (1 KB = 1,024 bytes). */
export function plainByteSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "an unknown amount";
  if (bytes === 1) return "1 byte";
  const units = ["KB", "MB", "GB", "TB"];
  if (bytes < 1024) return `${Math.round(bytes)} bytes`;
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(1)} ${units[unit]}`;
}

/** Windows paths as people type them, without the long-path prefix. */
function plainPath(path: string): string {
  return displayLocalPath(path.trim());
}

/** Same as plainPath, for paths anywhere inside a phrase. */
function plainPathsIn(text: string): string {
  return text.replace(/\\\\\?\\UNC\\/gi, "\\\\").replace(/\\\\\?\\/g, "");
}

/** Removes parenthesised Windows error text such as "(Access is denied. (os error 5))". */
function withoutOsErrors(text: string): string {
  return text
    .replace(/\s*\((?:[^()]|\([^()]*\))*\)/g, (group) => (/\bos error \d+/.test(group) ? "" : group))
    .replace(/\s{2,}/g, " ")
    .trim();
}

/** Removes every parenthesised aside, nested one level deep. */
function withoutAsides(text: string): string {
  return text.replace(/\s*\((?:[^()]|\([^()]*\))*\)/g, "").replace(/\s{2,}/g, " ").trim();
}

const SENTENCE_BREAK = /(?<=[.!?])\s+(?=[A-Z"“])/;

// Verbs that also start plain statements ("Scan finished.", "Move is
// incomplete…") count as an instruction only when an object follows.
const NEXT_STEP_START = /^(?:(?:Press|Let|Re-scan|Rescan|Back up|Choose|Restart|Close|Try|Reload|Check|Wait|Use|Turn|Pick|Select|Make|Refresh|Look|Compare|Free|Reinstall|Run|Finish|Include|Allow|Go|Decide|Don't|Do not|Sign in|Enter|Type|Install|Exit)\b|(?:Move|Scan|Save|Delete|Restore|Keep|Leave|Remove|Add|Open|Start|Review|Create)\s+(?:the|that|this|it|them|a|an|your|those|its|again|each|every|one|Recovery|Code|Settings)\b)/;

interface SplitText {
  first: string;
  middle: string | null;
  next: string | null;
  sentences: string[];
}

/**
 * Splits plain backend text into what happened, what it means and what to do
 * next, without rewording it. A trailing run of instructions ("Press Check
 * again…", "Restart Code Hangar…") becomes the next step.
 */
function splitPlainText(text: string): SplitText {
  const sentences = text.trim().split(SENTENCE_BREAK).map((part) => part.trim()).filter(Boolean);
  if (sentences.length <= 1) {
    return { first: sentences[0] ?? "", middle: null, next: null, sentences };
  }
  let nextStart = sentences.length;
  while (nextStart > 1 && NEXT_STEP_START.test(sentences[nextStart - 1])) nextStart -= 1;
  const middle = sentences.slice(1, nextStart).join(" ");
  const next = sentences.slice(nextStart).join(" ");
  return { first: sentences[0], middle: middle || null, next: next || null, sentences };
}

// ---------------------------------------------------------------------------
// Prefixes that describe the backend's plumbing, not what happened

/** `DbError::FileRead` wraps refusals that have nothing to do with reading a file. */
const MISLEADING_PREFIX = /^file read error:\s*/i;
/** Contract prefix from `DbError::OperationCancelled` (read by App.tsx too). */
const CANCELLED_PREFIX = "operation cancelled: ";

function stripPlumbing(raw: string): { text: string; cancelled: boolean } {
  let text = raw.trim();
  let cancelled = false;
  for (;;) {
    if (MISLEADING_PREFIX.test(text)) {
      text = text.replace(MISLEADING_PREFIX, "");
      continue;
    }
    if (text.toLowerCase().startsWith(CANCELLED_PREFIX)) {
      text = text.slice(CANCELLED_PREFIX.length).trim();
      cancelled = true;
      continue;
    }
    return { text, cancelled };
  }
}

// ---------------------------------------------------------------------------
// Rule helpers

const WINDOWS_REASONS: Array<[RegExp, string]> = [
  // bound_fs handle refusals: the cause may be a link, an online-only file or a
  // synced one, so name no single cause.
  [/offline, recall-on-access, cloud-backed/, "a file or folder may be a link or synced by a cloud service"],
  [/os error 5\b|access is denied/i, "Windows denied access to a file"],
  [/os error 32\b|being used by another process/i, "a file is in use by another program"],
  [/os error 112\b|not enough space on the disk/i, "the drive is full"],
  [/os error 2\b|os error 3\b|cannot find the (?:file|path) specified/i, "a file or folder is missing"]
];

function windowsReason(detail: string): string {
  for (const [pattern, reason] of WINDOWS_REASONS) {
    if (pattern.test(detail)) return reason;
  }
  return "Windows reported a problem reading or writing a file";
}

function heldItemStateReason(status: string): string {
  switch (status.trim().toLowerCase()) {
    case "restored": return "this item was already restored";
    case "permanently_deleted":
    case "purged": return "this item was already deleted permanently";
    case "deleting": return "a permanent delete is working on this item";
    default: return "this item is in a state Code Hangar can't act on right now";
  }
}

interface ItemReason {
  pattern: RegExp;
  /** Clause for a summary of several files. */
  summary: string;
  /** Clause after "{path}: " for one file. */
  perFile: string;
  /** A re-scan and a new cleanup check can clear it. */
  fixedByRescan: boolean;
}

/**
 * Per-file reasons after "Code Hangar didn't start this because N files can't
 * be handled safely right now." (and the old "Operation Plan revalidation
 * failed for N items."). The first match wins for each file.
 */
const ITEM_REASONS: ItemReason[] = [
  {
    pattern: /changed since the preview was built|the file changed since the cleanup check/,
    summary: "some files changed since the cleanup check",
    perFile: "changed since the cleanup check",
    fixedByRescan: true
  },
  {
    pattern: /file is no longer present|the file is gone from its folder/,
    summary: "some files are gone from their folder",
    perFile: "gone from its folder",
    fixedByRescan: true
  },
  {
    pattern: /missing from node table|file path is empty|no stable volume\/file identity|no parseable modification-time proof|re-scan the project/,
    summary: "Code Hangar's list is missing details for some files",
    perFile: "missing details in Code Hangar's list",
    fixedByRescan: true
  },
  {
    pattern: /runtime handle proof failed|couldn't open this file safely/,
    summary: "some files couldn't be opened to check them",
    perFile: "couldn't be opened to check it",
    fixedByRescan: true
  },
  {
    pattern: /not a proven local path|can't confirm this is a plain file/,
    summary: "some files aren't plain files on this PC",
    perFile: "not a plain file on this PC",
    fixedByRescan: false
  },
  {
    pattern: /cloud-backed|synced by a cloud service/,
    summary: "files synced by a cloud service, such as OneDrive, are never moved",
    perFile: "synced by a cloud service, such as OneDrive",
    fixedByRescan: false
  },
  {
    pattern: /reparse\/symlink\/junction removal is disabled|a link \(junction or symlink\)/,
    summary: "links (junctions or symlinks) can't be moved safely yet",
    perFile: "a link (junction or symlink)",
    fixedByRescan: false
  },
  {
    pattern: /file is sensitive or protected|a private or protected file/,
    summary: "private or protected files are included, and including them wasn't allowed",
    perFile: "a private or protected file, and including those wasn't allowed",
    fixedByRescan: false
  }
];

const SHOWN_BLOCKED_FILES = 3;
const ITEM_PATH_START = /^(?:\\\\\?\\)?(?:[A-Za-z]:\\|\\\\)/;
const ITEM_LINE = /^((?:\\\\\?\\)?(?:[A-Za-z]:\\|\\\\)[^:]*): ([\s\S]+)$/;

/**
 * Splits the " {path}: {reason}." list into items. A new item starts where a
 * Windows path follows a space outside parentheses, so a path inside a
 * reason's "(…)" never starts one.
 */
function splitBlockedItems(list: string): string[] {
  const items: string[] = [];
  let depth = 0;
  let start = 0;
  for (let index = 0; index < list.length; index += 1) {
    const char = list[index];
    if (char === "(") depth += 1;
    else if (char === ")") depth = Math.max(0, depth - 1);
    else if (depth === 0 && /\s/.test(char) && ITEM_PATH_START.test(list.slice(index + 1))) {
      const item = list.slice(start, index).trim();
      if (item) items.push(item);
      start = index + 1;
    }
  }
  const last = list.slice(start).trim();
  if (last) items.push(last);
  return items;
}

function blockedItemsPresentation(count: number, text: string): Presentation {
  const list = text
    .replace(/^\s*Nothing changed\./, "")
    .replace(/\s*(?:And \d[\d,]* more\.|Additional issues omitted\.)\s*$/, "")
    .trim();
  const parsed = splitBlockedItems(list).map((item) => {
    const match = ITEM_LINE.exec(item);
    if (!match) return null;
    const reason = withoutFinalStop(match[2]);
    return { path: match[1], reason, known: ITEM_REASONS.find((entry) => entry.pattern.test(reason)) ?? null };
  });
  const lines = parsed.length > 0 && parsed.every(Boolean) ? (parsed as Array<NonNullable<(typeof parsed)[number]>>) : null;

  const found = lines
    ? lines.map((line) => line.known).filter((entry): entry is ItemReason => entry !== null)
    : ITEM_REASONS.filter((entry) => entry.pattern.test(text));
  const unknownReason = lines ? lines.some((line) => line.known === null) : found.length === 0;
  const rescanHelps = unknownReason || found.some((entry) => entry.fixedByRescan);
  const staysBlocked = found.some((entry) => !entry.fixedByRescan);

  let listed: string;
  if (lines) {
    const shown = lines.slice(0, SHOWN_BLOCKED_FILES).map((line) => {
      const reason = line.known ? line.known.perFile : withoutAsides(plainPathsIn(line.reason));
      return `${plainPath(line.path)}: ${reason}.`;
    });
    const more = Math.max(0, count - shown.length);
    listed = ` ${shown.join(" ")}${more > 0 ? ` And ${more.toLocaleString("en-US")} more.` : ""}`;
  } else {
    const summaries = [...new Set(found.map((entry) => entry.summary))];
    listed = summaries.length > 0 ? ` Why: ${summaries.join("; ")}.` : "";
  }

  const withoutThem = "run the cleanup check on a folder or file without them.";
  let nextStep: string;
  if (rescanHelps && staysBlocked) {
    nextStep = `Re-scan the project, then press Check again. If some still can't be handled, ${withoutThem}`;
  } else if (staysBlocked) {
    nextStep = capitalise(withoutThem);
  } else {
    nextStep = "Re-scan the project, then press Check again.";
  }
  return {
    reason: `${plural(count, "file", "files")} can't be handled safely right now`,
    detail: `${NOTHING_BACKED_UP_OR_MOVED}${listed}`,
    nextStep
  };
}

/** A finished backup that can't be used for one file. Before a move, nothing was moved. */
function backupCopyPresentation(reason: string, why: string | null, input: string): Presentation {
  const beforeMove = /Nothing was moved\./.test(input);
  const parts = [why ? sentence(capitalise(withoutOsErrors(why))) : null, beforeMove ? "Nothing was moved." : null]
    .filter((part): part is string => Boolean(part));
  return {
    reason,
    detail: parts.length > 0 ? parts.join(" ") : null,
    nextStep: beforeMove ? "Back up again, then move." : "Back up again."
  };
}

function moveIncompletePresentation(failed: number, skipped: number): Presentation {
  const parts: string[] = [];
  if (failed > 0) parts.push(`${plural(failed, "file", "files")} couldn't be moved`);
  if (skipped > 0) parts.push(`${plural(skipped, "file was", "files were")} skipped`);
  const counts = parts.length > 0 ? parts.join(" and ") : "some files didn't move";
  return {
    reason: counts,
    headline: `The move didn't finish: ${counts}.`,
    detail: "Any files that did move are in the recovery folder, and you can restore them from Recovery. The project stays in your lists.",
    nextStep: "Open Recovery to see what moved."
  };
}

/** Why Code Hangar moves files only within one drive (hangar-api recovery_folder_other_drive_message). */
const ONE_DRIVE_ONLY = "Code Hangar moves files only within one drive for now. A move to another drive would make new copies without some Windows details, such as permissions. A restore couldn't bring those back.";
/** The same guard for Restore to another folder… (hangar-api restore_folder_other_drive_message). */
const ONE_DRIVE_RESTORE = "Code Hangar restores files only within one drive for now. A restore to another drive would make a new copy without some Windows details, such as permissions.";

/**
 * A move that ran but moved nothing: no file left the project and nothing is
 * in the recovery folder, so the same backup can be used again. `firstReason`
 * is the first failed file's own backend text, put into plain words too.
 */
function moveNothingMovedPresentation(failed: number, skipped: number, firstReason?: string): Presentation {
  const parts: string[] = [];
  if (failed > 0) parts.push(`${plural(failed, "file", "files")} couldn't be moved`);
  if (skipped > 0) parts.push(`${plural(skipped, "file was", "files were")} skipped`);
  const counts = parts.length > 0 ? parts.join(" and ") : "no file could be moved";
  const inner = firstReason?.trim() ? presentBackendMessage(firstReason.trim()) : null;
  return {
    reason: inner ? inner.reason : counts,
    headline: `Nothing was moved: ${counts}.`,
    detail: [
      inner ? sentence(capitalise(inner.reason)) : null,
      "Your files are still in the project, nothing is in the recovery folder, and your backup is still ready."
    ].filter(Boolean).join(" "),
    nextStep: inner?.nextStep ?? "Fix what the reason says, then press Move to recovery folder… again."
  };
}

function folderNotEmptyPresentation(problem: string, why?: string): Presentation {
  return {
    reason: `the files moved to the recovery folder, but ${problem}`,
    headline: `The files moved to the recovery folder, but ${problem}.`,
    detail: why ? `${why} The project stays in your lists.` : "The project stays in your lists.",
    nextStep: "Look at what's left in the folder."
  };
}

/** What the folder still holds: a path, or an item Code Hangar couldn't read. */
function leftoverItem(detail: string): string {
  return /^an item Code Hangar can't read\b/.test(detail) ? "an item Code Hangar can't read" : plainPath(detail);
}

/**
 * A move to the recovery folder that stopped part-way. Files may already have
 * moved, so this never reads as "Couldn't move the files".
 */
function moveStoppedPresentation(cause: string, recordLost: boolean): Presentation {
  return {
    reason: cause,
    headline: sentence(`The move stopped before it finished: ${withoutFinalStop(cause)}`),
    detail: SOME_MAY_HAVE_MOVED,
    nextStep: recordLost ? `${RESTART_CHECKS_UNFINISHED} Then open Recovery to see which files moved.` : SEE_WHAT_MOVED
  };
}

const BACKUP_NOT_MADE = `${NO_BACKUP_RECORDED} ${ORIGINALS_STAY} ${PARTIAL_COPIES}`;
const BACKUP_NOT_RECORDED = `${NO_BACKUP_RECORDED} ${ORIGINALS_STAY} ${COPIES_NOT_A_BACKUP}`;

/**
 * Reasons a permanent-delete check can be refused before anything runs. Any
 * other "can't go ahead" reason may come after some files were deleted, so
 * only these may say "Nothing was deleted."
 */
const CHECK_REFUSED_BEFORE_START = /more than 5 minutes old|preview has expired|no currently held objects|nothing from this selection is in a recovery folder|preview was not found|preview was consumed|select at least one wholly eligible/;

// ---------------------------------------------------------------------------
// Rules, most specific first. Every pattern is taken from real Rust text; the
// test file lists the exact strings.

const RULES: Rule[] = [
  // --- The Codex answer source -----------------------------------------------
  {
    // hangar-ai codex_oauth couldnt_answer: Codex's own reason (or Code Hangar's
    // when Codex gave none) stays word for word, shown under a plain headline.
    // Codex's diagnostic output follows "Technical details:" and stays there.
    code: "codexCouldNotAnswer",
    tone: "failed",
    ignoreAction: true,
    pattern: /^Codex couldn't answer: ([\s\S]+?)(?:\s*No other AI was asked\.)?$/,
    present: (m) => ({
      reason: withoutFinalStop(m[1]),
      headline: "Codex couldn't answer.",
      detail: `${sentence(capitalise(m[1].trim()))} No other AI was asked.`,
      nextStep: null
    })
  },
  // --- Saved, then something went wrong ------------------------------------
  // edit_snapshot.rs returns these AFTER the file on disk was replaced, so they
  // never read "Couldn't save": the file did change. A Windows error inside
  // them is detail about the check afterwards, never the reason.
  {
    code: "savedUnchecked",
    tone: "unknownOutcome",
    ignoreAction: true,
    pattern: /^The file was saved, but Code Hangar couldn't check it afterwards(?: \(([\s\S]*)\))?\.?$/,
    present: (m) => ({
      reason: "the file was saved, but Code Hangar couldn't check it afterwards",
      headline: "Saved, but Code Hangar couldn't check the result.",
      detail: `Code Hangar couldn't read the file back${m[1] && OS_ERROR.test(m[1]) ? ` (${windowsReason(m[1])})` : ""} to confirm it holds your text.`,
      nextStep: PREVIOUS_VERSION_KEPT
    })
  },
  {
    code: "savedMismatch",
    tone: "unknownOutcome",
    ignoreAction: true,
    pattern: /^The saved file doesn't match what you asked for\./,
    present: () => ({
      reason: "the saved file doesn't match what you asked for",
      headline: "Saved, but the file doesn't match what you asked for.",
      detail: "The file changed on disk, but it doesn't hold exactly your text.",
      nextStep: PREVIOUS_VERSION_KEPT
    })
  },
  {
    code: "savedUnrecorded",
    tone: "info",
    ignoreAction: true,
    pattern: /^The file was saved, but Code Hangar couldn't finish recording its previous version\b/,
    present: () => ({
      reason: "the file was saved, but Code Hangar couldn't finish recording its previous version",
      headline: "Saved, but Code Hangar couldn't finish recording the previous version.",
      detail: "The file holds exactly your text.",
      nextStep: PREVIOUS_VERSION_KEPT
    })
  },
  {
    // Any other "saved, but": the change is on disk; only what follows failed.
    code: "savedWithProblem",
    tone: "info",
    ignoreAction: true,
    pattern: /^The (?:file|change) was saved, but ([\s\S]+?)\.(?=\s|$)/,
    present: (m) => {
      const rest = (m.input ?? "").slice((m.index ?? 0) + m[0].length).trim();
      return {
        reason: `the ${withoutOsErrors(m[0].replace(/^The /, "")).replace(/\.$/, "")}`,
        headline: sentence(`Saved, but ${withoutOsErrors(m[1])}`),
        detail: rest || null
      };
    }
  },

  // --- Deleting from Review & clean (delete_flow.rs, review_delete.rs) -----
  // Every one of these is refused before the first file is touched, so each
  // keeps its "Nothing was deleted/sent/changed" line.
  {
    code: "deleteExampleProject",
    tone: "refused",
    pattern: /^Example projects aren't real folders, so there's nothing to delete\./,
    present: () => ({
      reason: "example projects aren't real folders, so there's nothing to delete",
      detail: "Nothing changed.",
      nextStep: null
    })
  },
  {
    code: "deleteCheckGone",
    tone: "refused",
    pattern: /^This check is more than 5 minutes old or was replaced by a newer one\. Nothing was deleted\./,
    present: () => ({
      reason: "this check is more than 5 minutes old or was replaced by a newer one",
      detail: "Nothing was deleted.",
      nextStep: "Press Check again."
    })
  },
  {
    code: "deleteConfirmationUsed",
    tone: "refused",
    pattern: /^Code Hangar needs a new confirmation for this delete\b/,
    present: () => ({
      reason: "Code Hangar needs a new confirmation for this delete",
      detail: "The last one was already used, has expired or was for another list. Nothing was deleted.",
      nextStep: "Press Check again."
    })
  },
  {
    code: "deleteCountMismatch",
    tone: "refused",
    pattern: /^The number of files you confirmed doesn't match the checked list\b/,
    present: () => ({
      reason: "the number of files you confirmed doesn't match the checked list",
      detail: "Nothing was deleted.",
      nextStep: "Press Check again."
    })
  },
  {
    code: "deleteListMismatch",
    tone: "refused",
    pattern: /^(?:This delete doesn't match the list you confirmed|A file in this list isn't inside the folder you checked|Files changed since you checked them), so nothing was deleted\./,
    present: (m) => ({
      reason: m[0].replace(/, so nothing was deleted\.$/, "").replace(/^(?:This|A|Files)\b/, (first) => first.toLowerCase()),
      detail: "Nothing was deleted.",
      nextStep: "Press Check again."
    })
  },
  {
    code: "deleteNotAcknowledged",
    tone: "refused",
    ignoreAction: true,
    pattern: /^Tick the box to confirm these files can't be recovered\. Nothing was deleted\./,
    present: () => ({
      reason: "the box that says these files can't be recovered isn't ticked",
      headline: "Tick the box to confirm these files can't be recovered.",
      detail: "Nothing was deleted.",
      nextStep: null
    })
  },
  {
    code: "deleteBackupRequired",
    tone: "refused",
    ignoreAction: true,
    pattern: /^Back up, then delete needs the backup made for this check\. Nothing was deleted\./,
    present: () => ({
      reason: "this check has no backup yet",
      headline: "Back up, then delete needs the backup made for this check.",
      detail: "Nothing was deleted.",
      nextStep: null
    })
  },
  {
    code: "deleteBackupNoLongerCovers",
    tone: "refused",
    pattern: /^The backup made for this check no longer covers every file, so nothing was deleted\./,
    present: () => ({
      reason: "the backup made for this check no longer covers every file",
      detail: "Nothing was deleted.",
      nextStep: "Press Check again, then back up again."
    })
  },
  {
    code: "deleteBackupUnusable",
    tone: "refused",
    pattern: /^The backup made for this check can't be used \(([\s\S]*)\)\. Nothing was deleted\./,
    present: (m) => ({
      reason: "the backup made for this check can't be used",
      detail: `${sentence(capitalise(withoutFinalStop(plainPathsIn(withoutOsErrors(m[1].trim())))))} Nothing was deleted.`,
      nextStep: "Back up again, then delete."
    })
  },
  {
    code: "deleteBackupNeverPrivate",
    tone: "refused",
    pattern: /^A backup for a delete never includes private files: they stay in the project\. Nothing was backed up\./,
    present: () => ({
      reason: "a backup for a delete never includes private files",
      detail: "Private files stay in the project. Nothing was backed up.",
      nextStep: null
    })
  },
  {
    code: "deleteModeUnavailable",
    tone: "refused",
    pattern: /^This way of deleting isn't available in this version of Code Hangar\. Nothing was deleted\./,
    present: () => ({
      reason: "this way of deleting isn't available in this version of Code Hangar",
      detail: "Nothing was deleted.",
      nextStep: null
    })
  },
  {
    code: "deleteNotPrepared",
    tone: "failed",
    pattern: /^Code Hangar couldn't prepare this delete\. Nothing was deleted\./,
    present: () => ({
      reason: "Code Hangar couldn't prepare this delete",
      detail: "Nothing was deleted.",
      nextStep: "Press Check again."
    })
  },
  {
    code: "recycleNotOffered",
    tone: "refused",
    pattern: /^Code Hangar isn't offering the Recycle Bin for these files\. Nothing was sent\./,
    present: () => ({
      reason: "Code Hangar isn't offering the Recycle Bin for these files",
      detail: "Nothing was sent.",
      nextStep: null
    })
  },
  // recovery_resolve (lib.rs recovery_resolve_message): a delete or Recycle
  // Bin send is only checked, never undone. Not a failure: it says what was
  // found. When the end can't be confirmed yet, file actions stay off.
  {
    code: "deleteCheckedUnresolved",
    tone: "unknownOutcome",
    ignoreAction: true,
    pattern: /^Checked: [\s\S]*Code Hangar can't confirm how the delete ended yet\b/,
    present: (m) => {
      const split = splitPlainText(m.input ?? m[0]);
      return {
        reason: "Code Hangar can't confirm how the delete ended yet",
        headline: split.first,
        detail: split.sentences.slice(1).join(" ") || null,
        nextStep: null
      };
    }
  },
  {
    code: "deleteChecked",
    tone: "info",
    ignoreAction: true,
    pattern: /^Checked: \d[\s\S]*(?:deleted|in the Recycle Bin) and \d/,
    present: (m) => {
      const split = splitPlainText(m.input ?? m[0]);
      return {
        reason: withoutFinalStop(split.first),
        headline: split.first,
        detail: split.sentences.slice(1).join(" ") || null,
        nextStep: null
      };
    }
  },
  // --- Start over (start_over.rs): Recovery kept while something is open ---
  {
    code: "startOverRecycleSafety",
    tone: "refused",
    pattern: /^An earlier Recycle Bin action still has safety copies to check, so Code Hangar didn't erase Recovery\. Nothing changed\./,
    present: () => ({
      reason: "an earlier Recycle Bin action still has safety copies to check",
      headline: "Code Hangar didn't erase Recovery: an earlier Recycle Bin action still has safety copies to check.",
      detail: "Nothing changed.",
      nextStep: "Decide what to do with the unfinished action first, or choose Keep Recovery."
    })
  },
  {
    code: "startOverViewerSave",
    tone: "refused",
    pattern: /^A file edited in Viewer has a save that didn't finish, so Code Hangar didn't erase Recovery\. Nothing changed\./,
    present: () => ({
      reason: "a file edited in Viewer has a save that didn't finish",
      headline: "Code Hangar didn't erase Recovery: a file edited in Viewer has a save that didn't finish.",
      detail: "Nothing changed.",
      nextStep: "Open that file in Viewer to put back the text from before or keep it as it is, or choose Keep Recovery."
    })
  },
  // --- Viewer (standalone_doc.rs) ------------------------------------------
  {
    code: "viewerUnusualSpelling",
    tone: "refused",
    pattern: /^Code Hangar can't open this location because it's written in an unusual way\./,
    present: () => ({
      reason: "this location is written in an unusual way",
      headline: "Code Hangar can't open this location because it's written in an unusual way.",
      detail: null,
      nextStep: "Open the file from File Explorer instead."
    })
  },
  {
    code: "broadFolderRefused",
    tone: "refused",
    pattern: /^This folder is too broad to add as one project\./,
    present: () => ({
      reason: "this folder is too broad to add as one project",
      detail: "Nothing was added.",
      nextStep: "Choose the project folder inside it instead."
    })
  },
  {
    code: "viewerFileInProject",
    tone: "refused",
    ignoreAction: true,
    pattern: /^This file is (?:also )?in your project ([\s\S]+?)\. Open it there to edit it\.(?:\s+(Nothing was changed\.))?$/,
    present: (m) => ({
      reason: `this file is in your project ${m[1]}`,
      headline: `This file is ${m[0].includes("is also in") ? "also " : ""}in your project ${m[1]}.`,
      detail: m[2] ?? null,
      nextStep: "Open it there to edit it."
    })
  },
  {
    code: "viewerOtherNamesUnknown",
    tone: "refused",
    pattern: /^This file has other names \(hard links\) that Code Hangar can't check, so it doesn't change it here\.$/,
    present: () => ({
      reason: "this file has other names (hard links) that Code Hangar can't check",
      headline: "This file has other names (hard links) that Code Hangar can't check, so it doesn't change it here.",
      detail: null,
      nextStep: null
    })
  },

  // --- Stops and cancels -------------------------------------------------
  {
    code: "backupStopped",
    tone: "stopped",
    pattern: /^Backup cancelled\. No verified backup was recorded\. Partial copies remain in ([\s\S]+?) - choose an empty folder for the next attempt\.?$/,
    present: (m) => ({
      reason: "you stopped the backup",
      detail: `${NO_BACKUP_RECORDED} Your originals stay where they are. The partial copies left in ${plainPath(m[1])} aren't a backup.`,
      nextStep: "Choose an empty folder when you back up again."
    })
  },
  {
    code: "backupStopped",
    tone: "stopped",
    pattern: /^backup stopped before it finished; no verified backup was recorded$|^The backup stopped before it finished, so there is no backup\./,
    present: () => ({
      reason: "the backup stopped before it finished",
      detail: BACKUP_NOT_MADE,
      nextStep: "Choose an empty folder when you back up again."
    })
  },
  {
    code: "permanentDeleteStopped",
    tone: "stopped",
    pattern: /^Stop requested by the caller; every undisposed topology group was preserved\.$/,
    present: () => ({
      reason: "you stopped the permanent delete",
      detail: `${LEFT_IN_RECOVERY} Files already deleted can't come back.`
    })
  },
  {
    code: "scanStopped",
    tone: "stopped",
    pattern: /^Scan cancelled\. Partial inventory remains incomplete\.$|^You stopped the scan\./,
    present: () => ({
      reason: "you stopped the scan",
      detail: "It keeps what it already read, so sizes and counts may be higher than shown."
    })
  },
  {
    code: "scanStopping",
    tone: "stopped",
    pattern: /^Stop requested\. Scanner will stop at the next safe point\.$|^Stopping the scan…/,
    present: () => ({
      reason: "stopping the scan…",
      headline: "Stopping the scan…",
      detail: "It stops at the next safe point and keeps what it already read."
    })
  },
  {
    code: "scanFolderInactive",
    tone: "stopped",
    pattern: /^Scan root no longer active\.$/,
    present: () => ({ reason: "this project folder was paused or removed, so its scan stopped" })
  },
  {
    code: "stopped",
    tone: "stopped",
    pattern: /^(?:[\s\S]*: )?cancelled\.?$/i,
    present: () => ({ reason: "stopped before it finished" })
  },

  // --- Problems inside Code Hangar ------------------------------------------
  {
    code: "internalError",
    tone: "failed",
    pattern: /(?:mutex|lock)(?: is)? poisoned/i,
    present: () => ({
      reason: "Code Hangar hit an internal problem",
      nextStep: "Restart Code Hangar, then try again."
    })
  },
  {
    code: "dataFileBusy",
    tone: "failed",
    pattern: /^sqlite error:[\s\S]*\b(?:database(?: table)? is locked|busy)\b/i,
    present: () => ({ reason: "Code Hangar's data file is busy", nextStep: "Wait a moment, then try again." })
  },
  {
    code: "dataFileFull",
    tone: "failed",
    pattern: /^sqlite error:[\s\S]*\bdatabase or disk is full\b/i,
    present: () => ({
      reason: "the drive with Code Hangar's data file is full",
      nextStep: "Free some space on that drive, then try again."
    })
  },
  {
    code: "dataFile",
    tone: "failed",
    pattern: /^sqlite error:/i,
    present: () => ({
      reason: "Code Hangar couldn't read or save its own list",
      nextStep: "Try again. If it keeps happening, restart Code Hangar."
    })
  },
  {
    code: "dataFileKey",
    tone: "failed",
    pattern: /database key material|Windows DPAPI|Windows CNG|Encrypted file-backed databases/i,
    present: (m) => ({
      reason: /unprotect/i.test(m.input ?? "")
        ? "Windows couldn't unlock the key to Code Hangar's data file"
        : "Code Hangar couldn't open the key to its data file",
      nextStep: "Restart Code Hangar, then try again."
    })
  },
  {
    code: "notInThisVersion",
    tone: "refused",
    pattern: /requires a mutation-enabled build|mutation feature is not compiled|unavailable in this technical build|^Decision providers require |^(?:command \S+ not found|unknown command:? \S+)$/i,
    present: () => ({
      reason: "this version of Code Hangar doesn't include it",
      headline: "This version of Code Hangar doesn't include this."
    })
  },
  {
    // New wording already names what is missing; keep it word for word.
    code: "notInThisVersion",
    tone: "refused",
    pattern: /^(This version of Code Hangar doesn't include [^.]+)\.(?:\s+([\s\S]*))?$/,
    present: (m) => ({
      reason: `t${m[1].slice(1)}`,
      detail: m[2]?.trim() || null
    })
  },
  {
    code: "desktopOnly",
    tone: "refused",
    pattern: /^Command \S+ is only available in the Tauri desktop runtime\.$/,
    present: () => ({
      reason: "this works only in the installed Code Hangar app",
      detail: "The preview you're using has no access to files on this PC."
    })
  },

  // --- One-use confirmation ---------------------------------------------------
  {
    code: "permanentDeleteConfirmationExpired",
    tone: "refused",
    pattern: /^final removal confirmation is invalid or expired$|^This permanent-delete check is more than 5 minutes old or was already used\b/,
    present: () => ({
      reason: "this permanent-delete check is more than 5 minutes old or was already used",
      detail: "Nothing was deleted.",
      nextStep: "Close this, press Refresh in Recovery (or Check again, if it shows that), then try again."
    })
  },
  {
    code: "confirmationNeeded",
    tone: "refused",
    pattern: /fresh mutation confirmation token is required|new one-use confirmation|requires a valid confirmation token|invalid confirmation binding|too many outstanding confirmation grants|^A permanent delete needs a fresh confirmation\b/i,
    present: () => ({
      reason: "this action needs a new confirmation",
      detail: "The last one was already used or has expired. Nothing changed.",
      nextStep: "Start the action again from its button."
    })
  },

  // --- Cleanup check no longer matches (old wording) ----------------------------
  {
    code: "checkOutdated",
    tone: "refused",
    pattern: /^Operation Plan envelope was altered\.|^This cleanup check no longer matches\b/,
    present: () => ({
      reason: "this cleanup check no longer matches the project",
      detail: NOTHING_BACKED_UP_OR_MOVED,
      nextStep: CHECK_AGAIN_THEN_BACK_UP
    })
  },
  {
    code: "checkOutdated",
    tone: "refused",
    pattern: /^Operation Plan is stale\.|^The concrete backup\/move scope changed\.|^The concrete files do not match the reviewed backup\/move scope\.|^(?:The files to back up and move|Files) changed since the cleanup check\b|^The files on disk no longer match the files to back up and move\b/,
    present: () => ({
      reason: "files changed since the cleanup check",
      detail: NOTHING_BACKED_UP_OR_MOVED,
      nextStep: CHECK_AGAIN_THEN_BACK_UP
    })
  },
  {
    code: "linkCheckRunning",
    tone: "refused",
    pattern: /^Operation Plan relationship evidence is incomplete\.|^The link check hasn't finished\b/,
    present: () => ({
      reason: "the link check hasn't finished",
      detail: `Code Hangar can't tell yet what else uses these files. ${NOTHING_BACKED_UP_OR_MOVED}`,
      nextStep: "Let the scan finish, then press Check again."
    })
  },
  {
    code: "linkCheckRunning",
    tone: "refused",
    pattern: /^Recoverable accounting is incomplete;|^Code Hangar hasn't finished working out the sizes and links\b/,
    present: () => ({
      reason: "Code Hangar hasn't finished checking every folder here",
      detail: NOTHING_BACKED_UP_OR_MOVED,
      nextStep: "Let the scan finish, then press Check again."
    })
  },
  {
    code: "notFullyScanned",
    tone: "refused",
    pattern: /^Operation Plan contains partial or opaque inventory evidence\.|^Some folders here weren't fully scanned\b/,
    present: () => ({
      reason: "some folders here weren't fully scanned",
      detail: NOTHING_BACKED_UP_OR_MOVED,
      nextStep: "Re-scan the project, then press Check again."
    })
  },
  {
    code: "itemsBlocked",
    tone: "refused",
    pattern: /^(?:Operation Plan revalidation failed for (\d+) items?|Code Hangar didn't start this because (\d+) files? can't be handled safely right now)\./,
    present: (m) => blockedItemsPresentation(Number(m[1] ?? m[2]), (m.input ?? "").slice((m.index ?? 0) + m[0].length))
  },
  {
    code: "nothingToMove",
    tone: "refused",
    pattern: /^Operation Plan has no concrete recoverable file items after revalidation\.$|^There are no files here that Code Hangar can back up and move\b/,
    present: () => ({
      reason: "there are no files here that Code Hangar can back up and move",
      detail: "Nothing changed."
    })
  },
  {
    code: "checkTargetUnclear",
    tone: "refused",
    pattern: /^unsafe operation-plan target: ([\s\S]*)$/,
    present: () => ({
      reason: "Code Hangar can't run a cleanup check on this item",
      detail: "Its place in the project doesn't add up. Nothing changed.",
      nextStep: "Re-scan the project, then try again."
    })
  },

  // --- Backup chosen for a move --------------------------------------------------
  {
    code: "backupDoesNotMatch",
    tone: "refused",
    pattern: /^The chosen backup (?:does not cover ([\s\S]+?)\. Create a verified backup of every file before moving\.$|doesn't include ([\s\S]+?), so nothing was moved\.)/,
    present: (m) => ({
      reason: "the backup doesn't include every file to move",
      detail: `It's missing ${plainPath(m[1] ?? m[2])}. Nothing was moved.`,
      nextStep: "Back up again, then move."
    })
  },
  {
    code: "backupDoesNotMatch",
    tone: "refused",
    pattern: /^The chosen backup (?:has no identity-bound source stamp for ([\s\S]+?)\. Re-create the backup before moving\.$|can't prove it matches ([\s\S]+?): it was made by an older version of Code Hangar\.)/,
    present: (m) => ({
      reason: "this backup was made by an older version of Code Hangar",
      detail: `It can't prove it matches ${plainPath(m[1] ?? m[2])}. Nothing was moved.`,
      nextStep: "Back up again, then move."
    })
  },
  {
    code: "backupDoesNotMatch",
    tone: "refused",
    pattern: /^The chosen backup (?:was created from a different reviewed identity for [\s\S]+?\. Re-create the plan and backup before moving\.$|was made for an earlier cleanup check of [\s\S]+?, so nothing was moved\.)/,
    present: () => ({
      reason: "this backup was made for an earlier cleanup check",
      detail: "Nothing was moved.",
      nextStep: "Press Check again, back up again, then move."
    })
  },
  {
    code: "backupNotUsable",
    tone: "refused",
    pattern: /^(?:backup (\S+) (?:was not found|is not a verified backup)$|Code Hangar can't find backup #\d+\.|Backup #\d+ wasn't fully checked, so it can't be used(?: for a move)?\.)/,
    present: (m) => ({
      reason: /not found|can't find backup/.test(m.input ?? "")
        ? "Code Hangar can't find that backup"
        : "that backup wasn't finished and checked, so it can't be used",
      nextStep: "Back up again."
    })
  },
  {
    code: "backupNotUsable",
    tone: "refused",
    pattern: /^backup manifest is missing or unreadable: |^The backup's list of files is missing or can't be read\b/,
    present: () => ({
      reason: "the backup's list of files is missing or can't be read",
      nextStep: "Back up again."
    })
  },
  {
    // BackupError::NotCovered. Before a move, " Nothing was moved." follows.
    code: "backupNotUsable",
    tone: "refused",
    pattern: /^The backup doesn't include ([\s\S]+?)\.(?= Nothing was moved\.|$)/,
    present: (m) => backupCopyPresentation(`the backup doesn't include ${plainPath(m[1])}`, null, m.input ?? "")
  },
  {
    // BackupError::PayloadUnusable: the saved copy is gone or no longer
    // matches. Before a move, " Nothing was moved." follows.
    code: "backupNotUsable",
    tone: "refused",
    pattern: /^The backup copy of ([\s\S]+?) can't be used: ([\s\S]+?)\.(?= Nothing was moved\.|$)/,
    present: (m) => backupCopyPresentation(`the backup copy of ${plainPath(m[1])} can't be used`, m[2], m.input ?? "")
  },

  // --- Move results ------------------------------------------------------------
  {
    // hangar-api recovery_folder_other_drive_message: the whole move is refused
    // before anything is recorded, when the picked folder is on another drive.
    code: "recoveryFolderOtherDrive",
    tone: "refused",
    pattern: /^The recovery folder ([\s\S]+?) is on a different drive from the files you're moving\./,
    present: () => ({
      reason: "the recovery folder is on a different drive from the project",
      detail: `${ONE_DRIVE_ONLY} Nothing was moved.`,
      nextStep: "Choose a recovery folder on the same drive as the project."
    })
  },
  {
    // hangar-api restore_folder_other_drive_message: Restore to another folder…
    // is refused at pick time (and again by the restore itself) before anything
    // is recorded, when the picked folder is on another drive.
    code: "restoreFolderOtherDrive",
    tone: "refused",
    pattern: /^The folder ([\s\S]+?) is on a different drive from the recovery folder that holds this file\./,
    present: () => ({
      reason: "the folder is on a different drive from the recovery folder",
      detail: `${ONE_DRIVE_RESTORE} Nothing was restored.`,
      nextStep: "Choose a folder on the same drive as the recovery folder."
    })
  },
  {
    // bound_fs guard_directory_chain, kept per file in Past actions: the same
    // refusal from inside the move or a restore (a deliberate guard, see
    // docs/PERMANENT_REMOVAL.md), so it names no single kind of folder.
    code: "recoveryFolderOtherDrive",
    tone: "refused",
    pattern: /^cross-volume quarantine\/restore is disabled until metadata-complete backup exists/,
    present: () => ({
      reason: "the file would have to move to a different drive",
      detail: `${ONE_DRIVE_ONLY} This file stayed where it was.`,
      nextStep: "Choose a folder on the same drive as the files."
    })
  },
  {
    // hangar-api mutation_move_start: the move ran, but no file left the
    // project, so the backup is still ready. The first file's own reason follows.
    code: "moveNothingMoved",
    tone: "failed",
    ignoreAction: true,
    // Rust writes the failed count with thousands separators ("1,240 files").
    pattern: /^Nothing was moved: ([\d,]+) files? couldn't be moved and ([\d,]+) (?:was|were) skipped\b[\s\S]*?(?: Reason for the first file: ([\s\S]+))?$/,
    present: (m) => moveNothingMovedPresentation(Number(m[1].replace(/,/g, "")), Number(m[2].replace(/,/g, "")), m[3])
  },
  {
    code: "moveIncomplete",
    tone: "failed",
    ignoreAction: true,
    pattern: /^Move is incomplete: (?:(\d+) failed and (\d+) skipped item\(s\)\.|(\d+) files? couldn't be moved and (\d+) (?:was|were) skipped\b)/,
    present: (m) => moveIncompletePresentation(Number(m[1] ?? m[3]), Number(m[2] ?? m[4]))
  },
  {
    code: "folderNotEmpty",
    tone: "failed",
    ignoreAction: true,
    pattern: /^The files were moved to the recovery folder, but Code Hangar couldn't check whether ([\s\S]+?) is now empty \([\s\S]*\), so the project stays in your lists\.?$/,
    present: (m) => folderNotEmptyPresentation(`Code Hangar couldn't check whether ${plainPath(m[1])} is empty`)
  },
  {
    code: "folderNotEmpty",
    tone: "failed",
    ignoreAction: true,
    pattern: /^The files were moved to the recovery folder, but Code Hangar couldn't look inside ([\s\S]+?) \([\s\S]*\), so the project stays in your lists\.?$/,
    present: (m) => folderNotEmptyPresentation(`Code Hangar couldn't look inside ${plainPath(m[1])}`)
  },
  {
    code: "folderNotEmpty",
    tone: "failed",
    ignoreAction: true,
    pattern: /^The files were moved to the recovery folder, but ([\s\S]+?) still holds something \(([\s\S]*)\), so the project stays in your lists\.?$/,
    present: (m) => folderNotEmptyPresentation(`${plainPath(m[1])} still holds something (${leftoverItem(m[2])})`)
  },
  {
    code: "folderNotEmpty",
    tone: "failed",
    ignoreAction: true,
    pattern: /^The files were moved to the recovery folder, but ([\s\S]+?) (isn't a plain folder on this PC|changed while Code Hangar was checking)\b[\s\S]*?, so the project stays in your lists\.?$/,
    present: (m) => (m[2].startsWith("isn't")
      ? folderNotEmptyPresentation(`${plainPath(m[1])} isn't a plain folder on this PC`, "It may be a link or a synced cloud folder.")
      : folderNotEmptyPresentation(`${plainPath(m[1])} changed while Code Hangar was checking it`))
  },
  {
    code: "folderNotEmpty",
    tone: "failed",
    ignoreAction: true,
    pattern: /^The files were moved to the recovery folder, but ([\s\S]+?), so the project stays in your lists\.?$/,
    present: (m) => folderNotEmptyPresentation(withoutOsErrors(plainPathsIn(m[1])))
  },
  {
    code: "folderNotEmpty",
    tone: "failed",
    ignoreAction: true,
    pattern: /^Cleanup root ([\s\S]+?) still contains residual content \(([\s\S]*)\); the project remains registered\.$/,
    present: (m) => folderNotEmptyPresentation(`${plainPath(m[1])} isn't empty yet`)
  },
  {
    code: "folderNotEmpty",
    tone: "failed",
    ignoreAction: true,
    pattern: /^Cleanup root ([\s\S]+?) is not a proven local plain directory; the project remains registered\.$/,
    present: (m) => folderNotEmptyPresentation(`Code Hangar can't confirm ${plainPath(m[1])} is a plain folder on this PC`)
  },
  {
    code: "folderNotEmpty",
    tone: "failed",
    ignoreAction: true,
    pattern: /^Cleanup root ([\s\S]+?) changed while residual absence was being proved; the project remains registered\.$/,
    present: (m) => folderNotEmptyPresentation(`${plainPath(m[1])} changed while Code Hangar was checking it`)
  },
  {
    code: "folderNotEmpty",
    tone: "failed",
    ignoreAction: true,
    pattern: /^Cannot (?:prove the cleanup root state for|enumerate cleanup residuals under) ([\s\S]+?): /,
    present: (m) => folderNotEmptyPresentation(`Code Hangar couldn't check whether ${plainPath(m[1])} is empty`)
  },
  {
    code: "recoveryFolderInsideProject",
    tone: "refused",
    pattern: /^the holding folder ([\s\S]+) is inside the folder being emptied$|^The recovery folder ([\s\S]+?) is inside the folder being emptied\./,
    present: () => ({
      reason: "the recovery folder you picked is inside the folder you're moving",
      detail: "Nothing was moved.",
      nextStep: "Choose a recovery folder outside the project."
    })
  },
  {
    code: "destinationNotEmpty",
    tone: "refused",
    pattern: /^refusing to overwrite an occupied holding-area path: ([\s\S]+)$|^The recovery folder already has a file at ([\s\S]+?), and Code Hangar never overwrites\./,
    present: (m) => ({
      reason: `the recovery folder already has a file at ${plainPath(m[1] ?? m[2])}`,
      detail: NEVER_OVERWRITES,
      nextStep: "Choose an empty recovery folder."
    })
  },
  {
    // QuarantineError::Io / ::Sqlite (and their old wording). Both can happen
    // after some files already moved: the per-item journal writes and the
    // empty-folder cleanup run inside the move loop.
    code: "moveStopped",
    tone: "failed",
    ignoreAction: true,
    pattern: /^(?:quarantine io error|Couldn't move to the recovery folder): ([\s\S]*)$|^A file couldn't be moved \(([\s\S]*)\)\.$/,
    present: (m) => moveStoppedPresentation(windowsReason(m[1] ?? m[2]), false)
  },
  {
    code: "moveStopped",
    tone: "failed",
    ignoreAction: true,
    pattern: /^quarantine journal error: |^Code Hangar couldn't record the move to the recovery folder\b/,
    present: () => moveStoppedPresentation("Code Hangar couldn't save its record of the move", true)
  },
  {
    code: "moveStopped",
    tone: "failed",
    ignoreAction: true,
    pattern: /^checksum mismatch while moving ([\s\S]+)$|^The copy of ([\s\S]+?) in the recovery folder didn't match the original when checked\.$/,
    present: (m) => moveStoppedPresentation(`a moved file didn't match the original (${plainPath(m[1] ?? m[2])})`, false)
  },

  // --- Backup refusals and failures ------------------------------------------------
  {
    code: "notEnoughSpace",
    tone: "refused",
    pattern: /^insufficient destination space: need (\d+) bytes, (\d+) available$/,
    present: (m) => ({
      reason: "there isn't enough free space for this backup",
      detail: `It needs about ${plainByteSize(Number(m[1]))}, and that drive has ${plainByteSize(Number(m[2]))} free. ${NO_BACKUP_RECORDED}`,
      nextStep: "Choose a folder on a drive with more free space."
    })
  },
  {
    code: "notEnoughSpace",
    tone: "refused",
    pattern: /^Not enough free space for this backup: it needs about (.+?) and that drive has (.+?) free\./,
    present: (m) => ({
      reason: "there isn't enough free space for this backup",
      detail: `It needs about ${m[1]}, and that drive has ${m[2]} free. ${NO_BACKUP_RECORDED}`,
      nextStep: "Choose a folder on a drive with more free space."
    })
  },
  {
    code: "sameDrive",
    tone: "refused",
    pattern: /^refusing a large backup on the same disk; choose another disk or override$|^This backup is large and would be on the same drive as the originals\b/,
    present: (m) => ({
      reason: "this large backup would be on the same drive as the originals",
      detail: `If that drive fails, you'd lose both. ${NO_BACKUP_RECORDED}`,
      // A connected app's request is approved in Settings, whose form has no
      // same-drive switch (lib.rs approval_backup_error), so name only the folder.
      nextStep: /\bApprove action again\b/.test(m.input ?? "")
        ? "Choose a backup folder on another drive, then press Approve action again."
        : "Choose a folder on another drive, or turn on Backup options › Allow a backup folder on the same drive."
    })
  },
  {
    code: "destinationNotEmpty",
    tone: "refused",
    pattern: /^refusing to overwrite an existing backup target: ([\s\S]+)$|^The backup folder already has a file at ([\s\S]+?), and Code Hangar never overwrites\./,
    present: () => ({
      reason: "the backup folder already has a file with the same name",
      detail: `${NEVER_OVERWRITES} ${NO_BACKUP_RECORDED} ${PARTIAL_COPIES}`,
      nextStep: "Choose an empty folder."
    })
  },
  {
    code: "backupFolderRefused",
    tone: "refused",
    pattern: /^backup destination refused: the backup destination is inside the source folder$|^Code Hangar can't use that backup folder: it's inside the folder you're backing up\./,
    present: () => ({
      reason: "the backup folder you picked is inside the folder you're backing up",
      detail: NO_BACKUP_RECORDED,
      nextStep: "Choose a folder outside the project."
    })
  },
  {
    code: "backupFolderRefused",
    tone: "refused",
    pattern: /^backup destination refused: [\s\S]+ is a protected or sensitive location$|^Code Hangar can't use that backup folder: [\s\S]+ is a protected or private location\./,
    present: () => ({
      reason: "the backup folder is in a protected or private place",
      detail: NO_BACKUP_RECORDED,
      nextStep: "Choose another folder."
    })
  },
  {
    code: "backupFolderRefused",
    tone: "refused",
    pattern: /^backup destination refused: cannot prove free space|^Code Hangar can't use that backup folder: Code Hangar can't check the free space on that drive\./,
    present: () => ({
      reason: "Code Hangar can't check the free space on that drive",
      detail: NO_BACKUP_RECORDED,
      nextStep: "Choose a folder on another drive."
    })
  },
  {
    // backup.rs refuses a folder that already has an earlier backup's file
    // list in it BEFORE copying anything: one folder holds one backup.
    code: "backupFolderRefused",
    tone: "refused",
    pattern: /^Code Hangar can't use that backup folder: [\s\S]+? already holds a backup made earlier\b/,
    present: () => ({
      reason: "the backup folder already holds a backup made earlier, and one folder holds one backup",
      detail: `Nothing was copied. ${NO_BACKUP_RECORDED}`,
      nextStep: "Choose an empty folder."
    })
  },
  {
    code: "backupFolderRefused",
    tone: "refused",
    pattern: /^backup destination refused: |^Code Hangar can't use that backup folder: /,
    present: () => ({
      reason: "Code Hangar can't use that backup folder",
      detail: NO_BACKUP_RECORDED,
      nextStep: "Choose another folder."
    })
  },
  {
    code: "copyMismatch",
    tone: "failed",
    pattern: /^checksum mismatch after copying ([\s\S]+)$|^(?:Couldn't back up: the|The) copy of ([\s\S]+?) didn't match the original when checked\. Your originals stay where they are\.$/,
    present: (m) => ({
      reason: `a copy didn't match the original (${plainPath(m[1] ?? m[2])})`,
      detail: BACKUP_NOT_MADE,
      nextStep: "Try again. If it happens again, choose a folder on another drive.",
      action: "back up"
    })
  },
  {
    code: "copyMismatch",
    tone: "failed",
    pattern: /^checksum mismatch restoring ([\s\S]+)$|^The restored copy of ([\s\S]+?) didn't match when checked\.$/,
    present: (m) => ({
      reason: `a restored file didn't match its copy (${plainPath(m[1] ?? m[2])})`,
      detail: "Code Hangar stopped the restore.",
      nextStep: "Refresh Recovery to see where the file is now."
    })
  },
  {
    // BackupError::Sqlite and ::Manifest. The backup row is written last, so
    // no backup is recorded, even when every copy was made.
    code: "recordProblem",
    tone: "failed",
    pattern: /^(?:Couldn't back up: )?Code Hangar couldn't (record the backup|write the backup's list of files) \(/,
    present: (m) => ({
      reason: m[1] === "record the backup"
        ? "Code Hangar couldn't save its record of this backup"
        : "Code Hangar couldn't write the backup's list of files",
      detail: BACKUP_NOT_RECORDED,
      nextStep: "Try again with an empty folder. If it keeps happening, restart Code Hangar.",
      action: "back up"
    })
  },
  {
    // BackupError::Io
    code: "fileProblem",
    tone: "failed",
    pattern: /^Couldn't back up: ([\s\S]*)$|^A file couldn't be (?:read or )?copied \(([\s\S]*)\)\.(?: Your originals stay where they are\.)?$/,
    present: (m) => ({
      reason: windowsReason(m[1] ?? m[2]),
      detail: BACKUP_NOT_MADE,
      nextStep: "Try again, or choose another folder.",
      action: "back up"
    })
  },

  // --- Links and online-only files ----------------------------------------------------
  {
    code: "linkNotMovable",
    tone: "refused",
    pattern: /reparse-link removal is disabled|reparse\/symlink\/junction removal is disabled|^refusing to move reparse source |^refusing to back up through a reparse point: |^restore source is a reparse point|held copy is a reparse point|^Code Hangar can't move links \(junctions or symlinks\)|^Code Hangar won't (?:move a link or junction|back up through a link or junction): |^The copy in the recovery folder is a link, so Code Hangar won't follow it: |^Code Hangar didn't delete it permanently: the copy is a link: /,
    present: () => ({
      reason: "this includes a link (junction or symlink)",
      detail: "Code Hangar can't handle links in a way it could undo yet, so it didn't change them."
    })
  },
  {
    // Only the explicit cloud refusals. The generic handle refusals that also
    // list "cloud-backed" can mean a link or Code Hangar's own folder too, and
    // are read by the family rules below.
    code: "onlineOnly",
    tone: "refused",
    pattern: /^refusing to (?:move|back up) cloud-backed source|^refusing to mutate cloud-backed path |^restore source is cloud-backed|held copy is cloud-backed|^file is cloud-backed and cannot participate|^Code Hangar won't (?:move|back up) a file synced by a cloud service\b|^The copy in the recovery folder is synced by a cloud service\b|^Code Hangar didn't delete it permanently: the copy is synced by a cloud service\b/,
    present: () => ({
      reason: "this includes a file synced by a cloud service, such as OneDrive",
      detail: "Code Hangar never moves or deletes files like these, and never downloads them."
    })
  },
  {
    // bound_fs handle refusals that reach the screen on their own, for example
    // as one file's reason in a move. The cause may be a link, an online-only
    // file or Code Hangar's own folder, so name no single cause.
    code: "notPlainFile",
    tone: "refused",
    pattern: /^(?:scratch root is reparse,|archive proof refuses|mutation refuses) offline\b/,
    present: () => ({
      reason: "a file or folder may be a link or synced by a cloud service",
      detail: "Code Hangar only changes plain files on this PC, so it didn't change this one."
    })
  },

  // --- Restore -------------------------------------------------------------------
  {
    code: "restoreSpotTaken",
    tone: "refused",
    pattern: /^restore destination became occupied: ([\s\S]+)$|^Something is already at ([\s\S]+?), and Code Hangar never overwrites\./,
    present: (m) => ({
      reason: `a file is already at ${plainPath(m[1] ?? m[2])}`,
      detail: NEVER_OVERWRITES,
      nextStep: "Move that file away, or restore to another folder."
    })
  },
  {
    code: "restoreSpotProtected",
    tone: "refused",
    pattern: /^restore destination is protected or sensitive: ([\s\S]+)$|^Code Hangar won't restore into a protected or private location: /,
    present: () => ({
      reason: "the original location is a protected or private place",
      detail: "Nothing was restored.",
      nextStep: "Restore to another folder instead."
    })
  },
  {
    code: "recoveryItemMissing",
    tone: "refused",
    pattern: /^quarantine entry (\S+) not found$|^Code Hangar has no item #\d+ in a recovery folder\./,
    present: () => ({
      reason: "Code Hangar can't find this item in Recovery any more",
      nextStep: "Refresh Recovery to see the current list."
    })
  },
  {
    code: "recoveryItemState",
    tone: "refused",
    pattern: /^quarantine entry \S+ is not (restorable|purgeable) \(status: ([^)]*)\)$|^Item #\d+ can't be (restored|deleted permanently) right now \(its state is ([^)]*)\)/,
    present: (m) => {
      const deleting = m[1] === "purgeable" || m[3] === "deleted permanently";
      const state = m[2] ?? m[4];
      return {
        reason: heldItemStateReason(state),
        detail: deleting ? "Nothing was deleted." : null,
        nextStep: /^(?:permanently_deleted|purged)$/i.test(state.trim())
          ? "Refresh Recovery to see the current list."
          : "Refresh Recovery to see where it is now."
      };
    }
  },
  {
    // RestoreError::Io
    code: "fileProblem",
    tone: "failed",
    pattern: /^Couldn't restore: ([\s\S]*)$|^A file couldn't be restored \(([\s\S]*)\)\.$/,
    present: (m) => ({
      reason: windowsReason(m[1] ?? m[2]),
      nextStep: "Refresh Recovery to see where the file is now.",
      action: "restore"
    })
  },
  {
    code: "recordProblem",
    tone: "failed",
    pattern: /^Code Hangar couldn't record the restore\b/,
    present: () => ({
      reason: "Code Hangar couldn't save its record of this restore",
      nextStep: `${RESTART_CHECKS_UNFINISHED} Then refresh Recovery to see where the file is now.`,
      action: "restore"
    })
  },

  // --- Permanent delete ---------------------------------------------------------------
  {
    code: "permanentDeleteRefused",
    tone: "refused",
    pattern: /^permanent delete refused: quarantine entry (\S+) has no linked backup$|^Code Hangar didn't delete item #\d+ permanently: it has no backup linked to it\./,
    present: () => ({
      reason: "this file has no backup, so it can't be deleted permanently",
      detail: "It stays in the recovery folder."
    })
  },
  {
    code: "permanentDeleteRefused",
    tone: "refused",
    pattern: /^permanent delete refused: the backup for entry (\S+) is unusable: |^Code Hangar didn't delete item #\d+ permanently: its backup can't be used\b/,
    present: () => ({
      reason: "this file's backup can't be used, so it can't be deleted permanently",
      detail: "It stays in the recovery folder."
    })
  },
  {
    // PurgeError::Io and ::Sqlite (the old one-file permanent delete).
    code: "fileProblem",
    tone: "failed",
    pattern: /^Couldn't delete permanently: ([\s\S]*)$|^A file couldn't be deleted \(([\s\S]*)\)\.$/,
    present: (m) => ({
      reason: windowsReason(m[1] ?? m[2]),
      detail: LEFT_IN_RECOVERY,
      nextStep: CHECK_WHAT_IS_LEFT,
      action: "delete permanently"
    })
  },
  {
    code: "recordProblem",
    tone: "failed",
    pattern: /^Code Hangar couldn't record the permanent delete\b/,
    present: () => ({
      reason: "Code Hangar couldn't save its record of this permanent delete",
      detail: LEFT_IN_RECOVERY,
      nextStep: RESTART_CHECKS_UNFINISHED,
      action: "delete permanently"
    })
  },
  {
    // FinalRemoveError::InvalidPreview. Some of its reasons come after files
    // were already deleted, so only the reasons checked before anything runs
    // may say "Nothing was deleted" (the next rule reads the others).
    code: "permanentDeleteCheckOutdated",
    tone: "refused",
    pattern: new RegExp(
      `^(?:final removal preview is invalid|Code Hangar can't go ahead with this permanent delete): [\\s\\S]*?(?:${CHECK_REFUSED_BEFORE_START.source})`
    ),
    present: () => ({
      reason: "the permanent-delete check is out of date",
      detail: "Nothing was deleted.",
      nextStep: "Close this, press Refresh in Recovery (or Check again, if it shows that), then try again."
    })
  },
  {
    code: "permanentDeleteHalted",
    tone: "failed",
    ignoreAction: true,
    pattern: /^final removal preview is invalid: |^Code Hangar can't go ahead with this permanent delete: /,
    present: () => ({
      reason: "Code Hangar couldn't confirm it was safe to go on with this permanent delete",
      detail: LEFT_IN_RECOVERY,
      nextStep: "Refresh Recovery to see what's still in the recovery folder."
    })
  },
  {
    code: "windowsPermissionDeclined",
    tone: "stopped",
    // Mirrors helper_reason_code in final_remove.rs, which calls any helper
    // failure mentioning "cancel" a declined Windows prompt.
    pattern: /(?:^final removal helper failed: |elevated-helper )[\s\S]*cancel/i,
    present: () => ({
      reason: "Windows permission wasn't given",
      detail: LEFT_IN_RECOVERY,
      nextStep: "Check Recovery to see what's left."
    })
  },
  {
    code: "permissionHelperProblem",
    tone: "failed",
    pattern: /elevated-helper /,
    present: (m) => {
      const text = m.input ?? "";
      // "Permission helper" is the voice guide's name for this part
      // (the interface wording contract, FinalRemoveReviewDialog rows).
      if (/identity|signature|signed|manifest/i.test(text)) {
        return {
          reason: "Code Hangar's permission helper couldn't be verified",
          detail: LEFT_IN_RECOVERY,
          nextStep: "Reinstall Code Hangar.",
          action: "delete permanently"
        };
      }
      if (/timed out|timeout/i.test(text)) {
        return {
          reason: "Code Hangar's permission helper didn't respond in time",
          detail: LEFT_IN_RECOVERY,
          nextStep: CHECK_WHAT_IS_LEFT,
          action: "delete permanently"
        };
      }
      return {
        reason: "Code Hangar's permission helper didn't work",
        detail: LEFT_IN_RECOVERY,
        nextStep: CHECK_WHAT_IS_LEFT,
        action: "delete permanently"
      };
    }
  },
  {
    code: "permissionHelperProblem",
    tone: "failed",
    pattern: /^final removal helper failed: /,
    present: () => ({
      reason: "Code Hangar's permission helper didn't work",
      detail: LEFT_IN_RECOVERY,
      nextStep: CHECK_WHAT_IS_LEFT,
      action: "delete permanently"
    })
  },
  {
    code: "permanentDeleteInterrupted",
    tone: "failed",
    ignoreAction: true,
    pattern: /^The internal progress observer failed; every undisposed topology group was preserved/,
    present: () => ({
      reason: "the permanent delete stopped because of a problem inside Code Hangar",
      detail: LEFT_IN_RECOVERY,
      nextStep: "Check Recovery to see what was deleted."
    })
  },
  {
    code: "extraWindowsData",
    tone: "refused",
    pattern: /^The held object has a named, non-default, or otherwise unproved NTFS stream\.|^This file has hidden extra data \(an alternate data stream\)/,
    present: () => ({
      reason: "this file has hidden extra data, so Code Hangar can't make its safety archive",
      detail: "It can't be deleted permanently, so it stays in the recovery folder."
    })
  },
  {
    code: "internalError",
    tone: "failed",
    pattern: /^final removal random source failed: /,
    present: () => ({
      reason: "Code Hangar hit an internal problem",
      detail: LEFT_IN_RECOVERY,
      nextStep: "Restart Code Hangar, then try again."
    })
  },
  {
    code: "permanentDeleteRunning",
    tone: "info",
    pattern: /^A same-process final-cleanup worker is (active|preparing its durable batch journal)\.$/,
    present: (m) => ({
      reason: m[1] === "active" ? "a permanent delete is running" : "a permanent delete is starting"
    })
  },
  {
    code: "permanentDeleteIdle",
    tone: "info",
    pattern: /^No final-cleanup batch is active or interrupted\.$/,
    present: () => ({ reason: "no permanent delete is running or unfinished" })
  },
  {
    code: "permanentDeleteUnconfirmed",
    tone: "unknownOutcome",
    pattern: /^A persisted final-cleanup batch is not coherently terminal|^A deleting holding entry has no exact batch-item relation|^Recovery (?:left at least one permanent-delete item ambiguous|found a permanent-delete batch whose requested\/item counts differ)\./,
    present: () => ({
      reason: "Code Hangar can't confirm how an earlier permanent delete ended",
      detail: "Another permanent delete can't start until this is settled.",
      nextStep: UNKNOWN_OUTCOME_NEXT
    })
  },
  {
    code: "permanentDeleteUnconfirmed",
    tone: "unknownOutcome",
    pattern: /^Batch item \S+/,
    present: () => ({
      reason: "Code Hangar can't confirm whether a file in an earlier permanent delete was deleted",
      detail: "It won't mark the file as deleted until it can prove it.",
      nextStep: UNKNOWN_OUTCOME_NEXT
    })
  },

  // --- Unfinished actions found at startup ------------------------------------------------
  {
    code: "unfinishedAction",
    tone: "refused",
    pattern: /^A previous mutation was interrupted and must be recovered first\.|^Interrupted operation journal entries need a user decision|^An earlier (?:action|backup, move, restore or permanent delete) didn't finish\b/,
    present: () => ({
      reason: "an earlier action didn't finish",
      detail: "Backup, move, restore and delete stay off until you choose what to do with it.",
      nextStep: "Decide what to do with the unfinished action first."
    })
  },
  {
    code: "nothingUnfinished",
    tone: "info",
    pattern: /^No interrupted operation journal entries need recovery\.$|^No earlier action was left unfinished\.$/,
    present: () => ({ reason: "no earlier action was left unfinished" })
  },
  {
    code: "undoOnly",
    tone: "refused",
    pattern: /^Interrupted operations can only be rolled back safely\.|^Code Hangar can only undo an unfinished action\./,
    present: () => ({
      reason: "an unfinished action can only be undone",
      detail: "Code Hangar never continues one."
    })
  },
  {
    code: "undoDone",
    tone: "info",
    pattern: /^Rollback completed from the journal\.$|^Undid the unfinished action(s?)\.$/,
    present: (m) => ({ reason: `undid the unfinished action${m[1] ?? ""}` })
  },
  {
    code: "restoreUnconfirmed",
    tone: "unknownOutcome",
    pattern: /^Recovery could not find either the held copy or the restore destination\.$/,
    present: () => ({
      reason: "Code Hangar can't confirm how this restore ended",
      detail: "It found the file neither in the recovery folder nor back in the project.",
      nextStep: `${UNKNOWN_OUTCOME_NEXT} Look in both folders before you decide what to do.`
    })
  },
  {
    code: "restoreUnconfirmed",
    tone: "unknownOutcome",
    ignoreAction: true,
    pattern: /^Recovery could not find either the held copy or the restore destination; the interrupted restore was abandoned/,
    present: () => ({
      reason: "Code Hangar closed an unfinished restore it couldn't confirm",
      detail: "It found the file neither in the recovery folder nor back in the project. It didn't mark it as restored. Other actions are no longer blocked.",
      nextStep: "Look for the file yourself before you do anything else with it."
    })
  },
  {
    code: "restoreContentDiffers",
    tone: "unknownOutcome",
    pattern: /^Recovery found the restore destination, but its content does not match the verified bytes recorded before the restore\.$/,
    present: () => ({
      reason: "the file at the restore location isn't the one Code Hangar moved",
      detail: "Its content doesn't match the copy checked before the restore.",
      nextStep: "Compare the two files yourself before you decide what to do."
    })
  },
  {
    code: "restoreContentDiffers",
    tone: "unknownOutcome",
    ignoreAction: true,
    pattern: /^Recovery found the restore destination with different content; the destination was preserved for manual review/,
    present: () => ({
      reason: "Code Hangar closed an unfinished restore without marking it as done",
      detail: "A different file is at the restore location, so Code Hangar left it as it is for you to check.",
      nextStep: "Compare the files yourself."
    })
  },
  {
    code: "restoreUnconfirmed",
    tone: "unknownOutcome",
    ignoreAction: true,
    pattern: /^Recovery found a restore destination, but the committed pending item has no durable result identity;/,
    present: () => ({
      reason: "Code Hangar can't confirm this restore",
      detail: "It found a file at the restore location but can't prove it's the restored one, so it kept every copy.",
      nextStep: "Compare the files yourself before you decide what to do."
    })
  },
  {
    code: "restoreNothingToUndo",
    tone: "info",
    ignoreAction: true,
    pattern: /^Legacy interrupted restore had no committed journal item, so no filesystem mutation could be proven;/,
    present: () => ({
      reason: "Code Hangar closed an old unfinished restore without undoing anything",
      detail: "It found no record that the restore changed any file.",
      nextStep: "If the files aren't back, restore them again from Recovery."
    })
  },
  {
    code: "undoStepRefused",
    tone: "unknownOutcome",
    pattern: /^Recovery refused /,
    present: () => ({
      reason: "Code Hangar didn't undo this step because it couldn't prove it was safe",
      detail: "It left those files as they are, and the action stays unfinished.",
      nextStep: UNKNOWN_OUTCOME_NEXT
    })
  },
  {
    // Every other startup-recovery note saved on an unfinished action
    // (recover.rs): each one leaves the action unresolved.
    code: "undoStepUnconfirmed",
    tone: "unknownOutcome",
    pattern: /^Recovery (?:could not|cannot|found|held identity|copied)\b/,
    present: () => ({
      reason: "Code Hangar couldn't confirm one step of an unfinished action",
      detail: "The action stays unfinished until Code Hangar can confirm it.",
      nextStep: UNKNOWN_OUTCOME_NEXT
    })
  },

  // --- Removing a project from AI apps' lists ----------------------------------------------
  {
    code: "appListsPartlyUpdated",
    tone: "failed",
    ignoreAction: true,
    pattern: /^Removed and recorded (\d+) change\(s\); some apps could not be updated: [\s\S]*What was removed is recoverable from Recover\.$/,
    present: (m) => ({
      reason: "some AI apps' project lists couldn't be updated",
      detail: `Code Hangar removed ${plural(Number(m[1]), "entry", "entries")} from the others and kept a copy of each. You can restore them from Recovery.`
    })
  },

  // --- Scan issues saved per file (frozen hangar-fs markers) ------------------------------------
  {
    code: "notFullyScanned",
    tone: "info",
    pattern: /^Scan item limit reached$/,
    present: () => ({
      reason: "not fully scanned: this scan reached its limit on how many files it reads",
      detail: "Sizes and counts here may be higher than shown."
    })
  },
  {
    code: "notFullyScanned",
    tone: "info",
    pattern: /^Directory item limit reached$/,
    present: () => ({
      reason: "not fully scanned: this folder has more items than one scan reads",
      detail: "Sizes and counts here may be higher than shown."
    })
  },

  // --- Generic file and record problems ------------------------------------------------------
  {
    code: "fileProblem",
    tone: "failed",
    // Old wording; "quarantine io error" is read by the moveStopped rule above.
    pattern: /^(backup|restore|purge) io error: ([\s\S]*)$/,
    present: (m) => {
      const reason = windowsReason(m[2]);
      switch (m[1]) {
        case "backup":
          return { reason, detail: BACKUP_NOT_MADE, nextStep: "Try again, or choose another folder.", action: "back up" };
        case "restore":
          return { reason, nextStep: "Refresh Recovery to see where the file is now.", action: "restore" };
        default:
          return { reason, detail: LEFT_IN_RECOVERY, nextStep: CHECK_WHAT_IS_LEFT, action: "delete permanently" };
      }
    }
  },
  {
    code: "fileProblem",
    tone: "failed",
    pattern: /^final removal io failed: ([\s\S]*)$/,
    present: (m) => ({ reason: windowsReason(m[1]), detail: LEFT_IN_RECOVERY, nextStep: CHECK_WHAT_IS_LEFT, action: "delete permanently" })
  },
  {
    code: "recordProblem",
    tone: "failed",
    // Old wording; "quarantine journal error" is read by the moveStopped rule above.
    pattern: /^(?:(backup)|restore|(purge)) journal error: |^(final removal) journal failed: |^mutation journal schema error: |^recovery journal error: /,
    present: (m) => ({
      reason: "Code Hangar couldn't save its record of this action",
      detail: m[1] ? BACKUP_NOT_RECORDED : m[2] || m[3] ? LEFT_IN_RECOVERY : null,
      nextStep: RESTART_CHECKS_UNFINISHED
    })
  },
  {
    code: "recordProblem",
    tone: "failed",
    pattern: /^backup manifest error: /,
    present: () => ({
      reason: "Code Hangar couldn't write the backup's list of files",
      detail: BACKUP_NOT_RECORDED,
      nextStep: "Try again with an empty folder."
    })
  },
  {
    code: "refusedForSafety",
    tone: "refused",
    pattern: /^refusing to |^unsafe backup path component in |^Code Hangar won't back up a file whose path isn't safe: /,
    present: () => ({ reason: "Code Hangar couldn't confirm this step was safe" })
  },
  {
    // Forensic proof messages from the permanent-delete and recovery paths.
    // They start lower-case and use proof vocabulary; the raw text stays in
    // Technical details.
    code: "internalCheck",
    tone: "failed",
    pattern: /^[a-z][\s\S]*\b(?:CAS|topology|disposition|guardian|nonce|capability|proof|authority|object_archive\/2|FileStreamInfo)\b/,
    present: () => ({ reason: "Code Hangar couldn't confirm this step was safe" })
  }
];

// ---------------------------------------------------------------------------
// Families whose remaining text is already written for people. Only the
// opening changes; the backend's own reason, and any instruction after it,
// are kept word for word.

interface PrefixFamily {
  code: string;
  tone: BackendMessageTone;
  pattern: RegExp;
  opening: string;
}

const PREFIX_FAMILIES: PrefixFamily[] = [
  { code: "valuesUnavailable", tone: "refused", pattern: /^Values unavailable:\s*/, opening: "Can't show editable values" },
  { code: "changesUnavailable", tone: "refused", pattern: /^Change review unavailable:\s*/, opening: "Can't show the changes" },
  { code: "projectTestsUnavailable", tone: "refused", pattern: /^Project checks unavailable:\s*/, opening: "Can't run project tests" }
];

const NOT_SAVED_RULES: Array<{ pattern: RegExp; headline: string; nextStep: string | null; tone?: BackendMessageTone; detail?: string }> = [
  {
    // A named stream on the file fails the same way on every retry, so no
    // "try again". (A download mark alone is accepted and carried over to the
    // new version; any other named stream is refused before the save starts.)
    pattern: /file stream inventory|an alternate data stream\) that Code Hangar can't keep/,
    headline: "Not saved: this file carries hidden extra data (an alternate data stream) that Code Hangar can't keep when it saves.",
    nextStep: null,
    detail: "Nothing was changed."
  },
  {
    // The same refusal for a folder around the file (or the folder that
    // keeps previous versions): the file itself isn't to blame.
    pattern: /directory stream inventory/,
    headline: "Not saved: a folder around this file carries hidden extra data (an alternate data stream), so Code Hangar won't change it.",
    nextStep: null,
    detail: "Nothing was changed."
  },
  {
    // The in-place write of a hard-linked file failed and was put back.
    pattern: /^writing failed \(.*\)\. The file was put back as it was\.$/,
    headline: "Not saved: writing to the file failed, so Code Hangar put it back as it was.",
    nextStep: null,
    detail: "Nothing was changed."
  },
  {
    pattern: /^Code Hangar couldn't keep the file's download mark/,
    headline: "Not saved: Code Hangar couldn't keep the file's download mark.",
    nextStep: null,
    detail: "Nothing was changed."
  },
  {
    pattern: /^the file changed (?:on disk|while its pre-edit identity was being proven)\. Reload it before applying this edit\.$/,
    headline: "Not saved: the file changed since you opened it.",
    nextStep: "Reload the file before you save this change."
  },
  {
    pattern: /^the draft changed after review\. Review the current draft again\.$/,
    headline: "Not saved: your changes were edited after you reviewed them.",
    nextStep: "Review the changes again, then save."
  },
  {
    pattern: /^review this change before applying it\.$/,
    headline: "Not saved: review the change first.",
    nextStep: null
  },
  {
    pattern: /^the new content is identical to the file on disk\.$/,
    headline: "Nothing to save: the file already has this content.",
    nextStep: null,
    tone: "info"
  },
  {
    pattern: /^the value is unchanged\.$/,
    headline: "Nothing to save: the value is unchanged.",
    nextStep: null,
    tone: "info"
  },
  {
    pattern: /snapshot/i,
    headline: "Not saved: Code Hangar couldn't keep a previous version first.",
    nextStep: "Try again.",
    detail: "It never changes a file without keeping one, so the file is unchanged."
  },
  {
    pattern: /^the (?:file|owning project) is no longer (?:attached to a project|registered)\.$/,
    headline: "Not saved: this file's project is no longer in Code Hangar.",
    nextStep: null
  },
  {
    pattern: /^this file is not UTF-8 text and cannot be edited here\.$/,
    headline: "Not saved: this file isn't plain text that Code Hangar can edit.",
    nextStep: null
  }
];

function presentNotSaved(rest: string, raw: string): BackendMessage {
  for (const rule of NOT_SAVED_RULES) {
    if (rule.pattern.test(rest)) {
      return {
        code: rule.tone === "info" ? "nothingToSave" : "notSaved",
        tone: rule.tone ?? "refused",
        headline: rule.headline,
        detail: rule.detail ?? null,
        nextStep: rule.nextStep,
        reason: withoutFinalStop(rule.headline.replace(/^(?:Not saved|Nothing to save):\s*/, "")),
        technical: raw
      };
    }
  }
  const split = splitPlainText(rest);
  return {
    code: "notSaved",
    tone: "refused",
    headline: sentence(`Not saved: ${withoutFinalStop(split.first)}`),
    detail: split.middle,
    nextStep: split.next,
    reason: withoutFinalStop(split.first),
    technical: raw
  };
}

const NOT_SENT = /^Not sent(?:\s*[—:-]\s*|\.?\s+|\.?$)/;
const NOTHING_LEFT_SUFFIX = /\s*Nothing left your machine\.$/;

function presentNotSent(rest: string, raw: string): BackendMessage {
  const reason = rest.replace(NOTHING_LEFT_SUFFIX, "").trim();
  const split = splitPlainText(reason);
  const because = split.first ? capitalise(split.first) : null;
  const detail = [because, split.middle].filter(Boolean).join(" ") || null;
  return {
    code: "notSent",
    tone: "refused",
    headline: "Not sent: nothing left this PC.",
    detail: detail ? sentence(detail) : null,
    nextStep: split.next,
    reason: split.first ? withoutFinalStop(split.first) : "nothing was sent",
    technical: raw
  };
}

// ---------------------------------------------------------------------------
// Public API

/** First sentences that already say what failed, or that nothing started. */
const SAYS_WHAT_FAILED = /^(?:Couldn't|Can't|Cannot|Not enough|This version of Code Hangar doesn't|Code Hangar (?:couldn't|can't|won't|didn't|isn't|has no|needs|hit))\b/;

/** Where backend text starts its technical details (hangar-ai codex_oauth TECHNICAL_DETAILS). */
const TECHNICAL_DETAILS_LINE = /\n+\s*Technical details:\s/;

/** Backend text that says the outcome is unknown and must not be retried. */
const DO_NOT_RETRY = /\bDon't start (?:it again|another one)\b/;

/** A Windows error code in text no rule recognises, such as "(os error 5)". */
const OS_ERROR = /\bos error \d+\b/i;

/** The reason in text no rule recognises: its own first sentence, Windows error codes in plain words. */
function unrecognisedReason(first: string): string {
  return OS_ERROR.test(first) ? windowsReason(first) : withoutFinalStop(plainPathsIn(first));
}

function headlineFor(rule: Rule, presentation: Presentation, context?: BackendMessageContext): string {
  const action = context?.action?.trim() || presentation.action;
  const usesAction = Boolean(action) && !rule.ignoreAction && (rule.tone === "refused" || rule.tone === "failed");
  if (usesAction) return sentence(`Couldn't ${action}: ${withoutFinalStop(presentation.reason)}`);
  return presentation.headline ?? sentence(capitalise(presentation.reason));
}

/**
 * Turns one backend message into plain words: a headline, what it means, the
 * next step, and the raw text for "Technical details".
 */
export function presentBackendMessage(raw: string, context?: BackendMessageContext): BackendMessage {
  const technical = typeof raw === "string" ? raw : String(raw ?? "");
  // Text after a line starting "Technical details:" (for example a program's own
  // diagnostic output) is only for the toggle: the plain parts never show it.
  const { text, cancelled } = stripPlumbing(technical.split(TECHNICAL_DETAILS_LINE)[0]);
  const action = context?.action?.trim();

  if (text.length === 0) {
    return {
      code: cancelled ? "stopped" : "unknown",
      tone: cancelled ? "stopped" : "failed",
      headline: cancelled ? "Stopped before it finished." : action ? `Couldn't ${action}.` : "Something didn't work.",
      detail: cancelled ? null : "Code Hangar got no reason for this.",
      nextStep: null,
      reason: cancelled ? "it stopped before it finished" : "Code Hangar got no reason for this",
      technical
    };
  }

  if (/^Not saved:\s*/.test(text)) return presentNotSaved(text.replace(/^Not saved:\s*/, ""), technical);
  if (NOT_SENT.test(text)) return presentNotSent(text.replace(NOT_SENT, ""), technical);
  for (const family of PREFIX_FAMILIES) {
    if (!family.pattern.test(text)) continue;
    const split = splitPlainText(text.replace(family.pattern, ""));
    return {
      code: family.code,
      tone: family.tone,
      headline: sentence(`${family.opening}: ${withoutFinalStop(split.first)}`),
      detail: split.middle,
      nextStep: split.next,
      reason: withoutFinalStop(split.first),
      technical
    };
  }

  for (const rule of RULES) {
    const match = text.match(rule.pattern);
    if (!match) continue;
    const presentation = rule.present(match);
    const tone = cancelled && rule.tone !== "info" ? "stopped" : rule.tone;
    return {
      code: rule.code,
      tone,
      headline: headlineFor({ ...rule, tone }, presentation, context),
      detail: presentation.detail ?? null,
      nextStep: presentation.nextStep ?? null,
      reason: withoutFinalStop(presentation.reason),
      technical
    };
  }

  // Not recognised: keep the backend's own words, only split into parts.
  const split = splitPlainText(text);
  const reason = unrecognisedReason(split.first);
  if (cancelled) {
    return {
      code: "stopped",
      tone: "stopped",
      headline: split.first,
      detail: split.middle,
      nextStep: split.next,
      reason,
      technical
    };
  }
  if (DO_NOT_RETRY.test(text) && split.sentences.length > 1) {
    // An unknown outcome is never a plain "Couldn't …" failure, and "Don't
    // start it again" always leads the next step.
    const rest = split.sentences.slice(1);
    const warning = rest.filter((part) => DO_NOT_RETRY.test(part));
    const others = splitPlainText([split.first, ...rest.filter((part) => !DO_NOT_RETRY.test(part))].join(" "));
    return {
      code: "unknown",
      tone: "unknownOutcome",
      headline: split.first,
      detail: others.middle,
      nextStep: [...warning, others.next].filter(Boolean).join(" "),
      reason,
      technical
    };
  }
  if (action && !SAYS_WHAT_FAILED.test(split.first)) {
    if (OS_ERROR.test(split.first)) {
      // A bare Windows error: say it in plain words; the code stays in Technical details.
      return {
        code: "fileProblem",
        tone: "failed",
        headline: sentence(`Couldn't ${action}: ${reason}`),
        detail: split.middle,
        nextStep: split.next,
        reason,
        technical
      };
    }
    const detail = [split.first, split.middle].filter(Boolean).join(" ");
    return {
      code: "unknown",
      tone: "failed",
      headline: `Couldn't ${action}.`,
      detail: detail || null,
      nextStep: split.next,
      reason,
      technical
    };
  }
  return {
    code: "unknown",
    tone: "failed",
    headline: split.first,
    detail: split.middle,
    nextStep: split.next,
    reason,
    technical
  };
}

/** The message text of anything a command can reject with. */
export function backendErrorText(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  return String(error);
}

/** presentBackendMessage for a caught error of any shape. */
export function presentBackendError(error: unknown, context?: BackendMessageContext): BackendMessage {
  return presentBackendMessage(backendErrorText(error), context);
}

function normaliseSpace(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

/**
 * Whether a failed save or restore still replaced the file on disk: "saved"
 * when the file holds the new text (or very likely does), "savedDifferent" when
 * it changed but not to that text, null when nothing was written. Callers use
 * it to stop showing text that is already on disk as an unsaved draft.
 */
export function savedDespiteError(error: unknown): "saved" | "savedDifferent" | null {
  const { code } = presentBackendError(error);
  if (code === "savedMismatch") return "savedDifferent";
  return code === "savedUnchecked" || code === "savedUnrecorded" || code === "savedWithProblem" ? "saved" : null;
}

/**
 * Move refusals that prove no file left the project: the move was refused
 * before anything was recorded, or it ran and moved nothing. After one of
 * these, the backup made for this check is still ready for another try. Every
 * other move error may follow files that already moved, so the backup must be
 * made again after a new check.
 */
const MOVE_REFUSALS_THAT_KEEP_THE_BACKUP: ReadonlySet<string> = new Set([
  "moveNothingMoved",
  "recoveryFolderOtherDrive",
  "recoveryFolderInsideProject"
]);

/** True when a rejected move left every file where the backup found it (see above). */
export function moveLeftEveryFileInPlace(message: BackendMessage): boolean {
  return MOVE_REFUSALS_THAT_KEEP_THE_BACKUP.has(message.code);
}

/** True when the raw text says something the plain parts don't already show word for word. */
export function technicalDetailsAddSomething(message: BackendMessage): boolean {
  const raw = normaliseSpace(message.technical);
  if (raw.length === 0) return false;
  const shown = normaliseSpace([message.headline, message.detail, message.nextStep].filter(Boolean).join(" "));
  return shown !== raw;
}

/** One line for places that only take text, such as the status bar. */
export function backendMessageLine(message: BackendMessage): string {
  return [message.headline, message.nextStep].filter(Boolean).join(" ");
}

export interface BackendErrorLineOptions {
  /**
   * What the caller knows didn't change ("Nothing was copied."). Said only for
   * a refusal or a failure: a stop or an unknown outcome never gets it.
   */
  unchanged?: string;
  /** The caller's next step, used only when the message brings none of its own. */
  next?: string;
}

/**
 * One line for a failed command in a place with no room for Technical details,
 * such as the status bar: "Couldn't {action}: {plain reason}.", what didn't
 * change, and the next step. A stop reads as a stop and an unknown outcome
 * keeps its "Don't start it again". Text no rule recognises keeps the
 * backend's own first sentence as the reason, so nothing useful is lost.
 */
export function backendErrorLine(error: unknown, action: string, options: BackendErrorLineOptions = {}): string {
  return describeFailure(presentBackendError(error, { action }), action, options, false);
}

/**
 * Like backendErrorLine, plus what the failure means (the plain detail), for
 * result banners that show a few sentences but no Technical details toggle.
 */
export function backendErrorParagraph(error: unknown, action: string, options: BackendErrorLineOptions = {}): string {
  return describeFailure(presentBackendError(error, { action }), action, options, true);
}

/**
 * The plain reason as a sentence, then the next step, for places whose own
 * label already says what failed ("Couldn't finish the search: …").
 */
export function backendReasonLine(error: unknown): string {
  const message = presentBackendError(error);
  return [sentence(capitalise(message.reason)), message.nextStep].filter(Boolean).join(" ");
}

function describeFailure(message: BackendMessage, action: string, options: BackendErrorLineOptions, withDetail: boolean): string {
  // Unrecognised text with an action reads "Couldn't {action}." and keeps the
  // backend's words in the detail; one line puts its first sentence back inline.
  const bare = message.code === "unknown" && message.tone === "failed" && message.headline === `Couldn't ${action}.`;
  const headline = bare && message.reason ? sentence(`Couldn't ${action}: ${message.reason}`) : message.headline;
  const detail = !withDetail || !message.detail
    ? null
    : bare
      ? message.detail.trim().split(SENTENCE_BREAK).slice(1).join(" ") || null
      : message.detail;
  const failed = message.tone === "refused" || message.tone === "failed";
  const unchanged = failed && options.unchanged && !(detail ?? "").includes(options.unchanged) ? options.unchanged : null;
  return [headline, detail, unchanged, message.nextStep ?? options.next ?? null]
    .filter((part): part is string => Boolean(part))
    .join(" ");
}
