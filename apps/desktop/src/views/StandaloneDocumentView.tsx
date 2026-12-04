import { AlertTriangle, Eye, FilePlus2, FolderArchive, FolderOpen, FolderPlus, Link2, LogOut, MessageSquareOff, NotebookPen, Pencil, RefreshCcw, Search, TerminalSquare, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";

import { ConceptHelp } from "../BeginnerHelp";
import { beginFileWrite } from "../editLifecycle";
import { viewerErrorText, type StandaloneApi } from "../standalone/standaloneApi";
import { viewerApi as defaultApi } from "../standalone/standaloneEditApi";
import { viewerFileName } from "../standalone/standaloneRouting";
import {
  listingKey,
  viewerActivePlace,
  viewerActiveTab,
  viewerDraftDirty,
  type ViewerAction,
  type ViewerDraft,
  type ViewerMode,
  type ViewerTab
} from "../standalone/standaloneSession";
import type { StandaloneDocument, StandaloneDraft, StandaloneFolderEntry, StandaloneOldCopyLocation, StandaloneSaveResult } from "../standalone/standaloneTypes";
import { viewerEncodingEditNote, viewerEncodingEditReason } from "../standalone/viewerEncoding";
import type { StandaloneSessionHandle } from "../standalone/useStandaloneSession";
import { rememberViewerDraftStamps, viewerDraftStampsAfterReopen } from "../standalone/viewerDraftStamps";
import { runViewerPutBackFlow, takeViewerHold, viewerEditorHeld, withViewerEditorHold, type ViewerHolds, type ViewerPutBackOutcome } from "../standalone/viewerEditorHold";
import { viewerCaseTwinEditing, viewerContinuedDraftBase, viewerDraftBase, viewerDraftHeldBack, viewerDraftStep, viewerLinkRequest, viewerLinkShowsDocument, viewerPutBackKeepsTyping, viewerUndoAvailable } from "../standalone/viewerDocumentRules";
import { viewerConflictWhere, viewerThreeWayApply } from "../standalone/viewerThreeWay";
import type { FilePreview } from "../types";
import { displayLocalPath, formatTimestamp } from "../ui";
import { PreviewPane } from "./project-center/PreviewPane";
import { ReaderFind, type ReaderFindHandle } from "./project-center/ReaderFind";
import { scrollToMarkdownFragment } from "./project-center/markdownReader";
import type { ApplyOnTopResult, EditorBinding } from "./project-center/types";
import { StandaloneAddToProjectsDialog, VIEWER_ADD_BLOCKED_BY_DRAFTS } from "./StandaloneAddToProjectsDialog";
import { StandaloneFolderList } from "./StandaloneFolderList";
import { StandalonePreviousVersions } from "./StandalonePreviousVersions";
import "./standalone.css";

/** The most Viewer edits: the same limit as project files. */
export const VIEWER_EDIT_LIMIT_BYTES = 2 * 1024 * 1024;

/** How long typing pauses before its draft is saved. */
export const VIEWER_DRAFT_DELAY_MS = 800;

/** `notas.md` → `notas.old.md` (depth 2: `notas.old.old.md`), as Code Hangar names the old copies it keeps of a file. */
export function oldCopyExample(name: string, depth = 1): string {
  const dot = name.lastIndexOf(".");
  const [stem, extension] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
  return `${stem}${".old".repeat(depth)}${extension}`;
}

/** Set or forget one file's kept-draft stamp, mirrored for a crash-screen Reopen. */
export function setDraftStamp(stamps: { current: Record<string, string> }, key: string, stamp: string | null) {
  if (stamp === null) delete stamps.current[key];
  else stamps.current[key] = stamp;
  rememberViewerDraftStamps(stamps.current);
}

function shortTime(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

// Day and minute, no seconds: "13 Nov 2026, 10:42".
function whenText(value: string): string {
  const ms = Date.parse(value);
  return Number.isNaN(ms) ? value : formatTimestamp(ms);
}

/** How long reading a kept draft may take before it counts as unreadable (so it is never saved over or deleted). */
export const VIEWER_DRAFT_READ_TIMEOUT_MS = 10_000;

/** A kept draft whose read failed: never "no draft". */
const DRAFT_UNREADABLE = "unreadable";

/**
 * Read a kept draft, but give up after `ms`: a read that hangs rejects, so the
 * draft counts as unreadable (kept, never saved over or deleted) instead of
 * leaving editing off for good. A late answer is ignored: the promise has
 * already settled.
 */
export function readDraftWithin<T>(read: () => Promise<T>, ms = VIEWER_DRAFT_READ_TIMEOUT_MS): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`reading it took longer than ${Math.round(ms / 1000)} seconds`)), ms);
    read().then(
      (value) => { clearTimeout(timer); resolve(value); },
      (error: unknown) => { clearTimeout(timer); reject(error); }
    );
  });
}

/** Per file: the generation (bumped by a save to the file or a discard) and the newest draft save started. */
export interface ViewerDraftCounters {
  generation: Record<string, number>;
  started: Record<string, number>;
}

/**
 * Save one draft. Resolves with when it was saved, or null when the draft was
 * settled meanwhile (saved to the file or discarded). A settled save removes
 * what it wrote only when no newer draft save of the same file started since:
 * a newer one may already hold newer text, and a draft is never lost.
 */
export async function keepViewerDraft(counters: ViewerDraftCounters, key: string, save: () => Promise<string>, discard: () => Promise<unknown>): Promise<string | null> {
  const generation = counters.generation[key] ?? 0;
  const mine = (counters.started[key] ?? 0) + 1;
  counters.started[key] = mine;
  const savedAt = await save();
  if ((counters.generation[key] ?? 0) !== generation) {
    if (counters.started[key] === mine) void discard().catch(() => undefined);
    return null;
  }
  return savedAt;
}

/** Said with a save record Code Hangar kept under the drive letter, before it told drives apart (F9). */
const VIEWER_OLDER_LAYOUT_RECORD = "Code Hangar recorded this before it told drives apart. If another drive used the same letter, this record may be about that drive's file, so compare the old copy in Previous versions first.";

export const VIEWER_COPY = {
  checking: (name: string) => `Checking whether ${name} is in your projects…`,
  file: (path: string) => `You're reading ${displayLocalPath(path)}. It isn't in your projects, so Code Hangar doesn't add it to your list, scan its folder or keep it in search.`,
  folder: (folder: string) => `You're reading ${displayLocalPath(folder)}. It isn't in your projects, so Code Hangar doesn't add it to your list, scan it or keep it in search.`,
  listUnavailable: "Code Hangar couldn't open your project list, so it can't tell whether this file is in one of your projects. You can read it; editing stays off.",
  addHelp: "Choose a folder to add as a project. Code Hangar suggests the nearest project folder and scans it after you confirm. Scanning only reads your files.",
  addWaitHelp: "Available once Code Hangar has checked that this isn't already in one of your projects.",
  openAnotherHelp: "Read another Markdown or text file in Viewer. Nothing is added to your projects.",
  exitHelp: "Close Viewer and go back to where you were. Your files stay as they are.",
  comments: "Comments are kept only for files in your projects. To comment on this file, add its folder to your projects.",
  nothingChosen: "Choose a file on the left to read it.",
  saved: (oldCopy: string | null, location: StandaloneOldCopyLocation | null = "appFolder") => {
    const where = location === "nextToFile" ? "next to the file" : "in Code Hangar's old copies folder";
    return oldCopy
      ? `Saved. The text from before is kept ${where} as ${oldCopy}, so you can undo.`
      : `Saved. The text from before is kept ${where}, so you can undo.`;
  },
  undoQuestion: (oldCopy: string | null) => `Put back the text from before your last save${oldCopy ? `, kept as ${oldCopy}` : ""}? The text it replaces is kept as a new old copy.`,
  editQuestion: (name: string) => `Edit ${name}? While you type, Code Hangar saves your changes as a draft in its own folder, so they survive a close. Saving to the file comes only after you review the change, and keeps the text from before as an old copy (like ${oldCopyExample(name)}) in Code Hangar's own folder, so you can undo.`,
  hardLink: (count: number) => `This file also appears under ${count} other ${count === 1 ? "name" : "names"} (a hard link). Saving changes it under every name.`,
  interruptedTitle: "A save of this file didn't finish.",
  interruptedBody: (oldCopy: string | null, location: StandaloneOldCopyLocation | null = "appFolder") => oldCopy
    ? `Code Hangar was saving this file when it stopped, so the file may be incomplete. The text from before that save is kept ${location === "nextToFile" ? "next to it" : "in Code Hangar's old copies folder"} as ${oldCopy}.`
    : "Code Hangar was saving this file when it stopped, so the file may be incomplete. The text from before that save is kept.",
  /** Asked before the text from before an unfinished save is put back. A waiting draft is never deleted by it. */
  interruptedPutBackQuestion: (name: string, draftTime: string | null, olderLayout = false) => `Put the text from before that save back into ${name}? The text the file has now is kept as a new old copy first.${draftTime ? ` Your draft from ${draftTime} stays in Code Hangar: putting back doesn't delete it, and it's still there when you choose Edit text.` : ""}${olderLayout ? ` ${VIEWER_OLDER_LAYOUT_RECORD}` : ""}`,
  /** A save record kept before Code Hangar told drives apart (F9). */
  interruptedOlderLayout: VIEWER_OLDER_LAYOUT_RECORD,
  /** A draft kept under the drive letter whose file doesn't match it (F9): never brought back on its own. */
  draftOtherDrive: (name: string, time: string) => `Code Hangar has a draft for ${name} from ${time}, kept before it told drives apart. This file isn't the text that draft started from, so the draft may belong to another drive that used the same letter. It's kept as it is and isn't mixed into this file.`,
  draftOtherDriveContinueHelp: "Open Edit text with that draft. Review change then shows every difference against this file, and nothing is saved to the file until you review it.",
  draftOtherDriveDeleteQuestion: (name: string) => `Delete the older draft kept for ${name}? Its changes were never saved to a file, so they can't be brought back. The file stays as it is.`,
  openOldCopiesFolder: "Open the old copies folder",
  openOldCopiesFolderHelp: "Open this file's old copies in File Explorer. They're in Code Hangar's own folder, not in yours.",
  discardQuestion: (name: string) => `Discard your unsaved changes to ${name}? Their draft is deleted too, and the file on disk stays as it is.`,
  closeQuestion: (name: string) => `Close ${name}? Your changes are saved as a draft, so they come back when you open this file in Viewer and choose Edit text.`,
  /** Text changed while a close was being settled: the tab stays open with it. */
  closeKeptOpen: (name: string) => `${name} stays open: its text changed while it was being closed, so your latest changes are still here.`,
  /** Text typed while a put back ran is kept, never replaced by the text put back. */
  typedDuringPutBack: (name: string) => `The text was put back into ${name}, but you typed while it was being put back, so your changes are kept here, unsaved. They were made to the text from before, so Code Hangar won't save them over the text put back unless you choose to: Apply my changes on top of the restored version, or Discard changes.`,
  /** The notice over text kept after a put back: nothing is applied until the person chooses. */
  keptAfterPutBack: (name: string) => `Your changes to ${name} were typed while its text was being put back, so they're still made to the text from before. Code Hangar won't save them until you choose what to do with them.`,
  keptAfterPutBackApply: "Apply my changes on top of the restored version",
  keptAfterPutBackApplyHelp: "Make the same edits you made to the text from before in the text that was put back, as an unsaved change. Nothing is saved yet: Review change shows every difference first. If an edit touches lines the put back changed too, nothing is applied and your text stays as it is.",
  keptAfterPutBackDiscardHelp: "Throw away the text you typed while the file was being put back. Code Hangar asks first. The file keeps the text that was put back.",
  keptAfterPutBackApplied: (name: string) => `Your edits are now made to ${name} as it is after the put back, as an unsaved change. Nothing is saved yet: Review change shows every difference first.`,
  keptAfterPutBackUnreadable: (name: string) => `Code Hangar couldn't read ${name} again as it is now, so your changes stay as they were. Try again in a moment.`,
  /** The file isn't exactly what the put back wrote any more: nothing is applied onto text the person hasn't seen. */
  keptAfterPutBackChanged: (name: string) => `Your changes weren't applied: ${name} changed on disk after the put back, so they would land on text you haven't seen. Your text stays here as it is, unsaved. Copy what you need, then Discard changes.`,
  /** An edit meets a region the put back changed: nothing is applied. */
  keptAfterPutBackConflict: (name: string, where: string) => `Your changes weren't applied to ${name}: ${where} of your text changed in the put back too, so Code Hangar can't tell which to keep. Your text stays here as it is, unsaved. Copy what you need, then Discard changes.`,
  keptAfterPutBackCopy: "Copy my text",
  keptAfterPutBackCopyHelp: "Copy all of your text to the clipboard. Nothing is saved or changed.",
  keptAfterPutBackCopied: (name: string) => `Copied your text for ${name} to the clipboard. Nothing was saved or changed.`,
  keptAfterPutBackCopyFailed: "Couldn't copy: the clipboard isn't available here. Select the text in the editor and copy it instead.",
  keptAfterPutBackSaveBlocked: "Not saved: these changes were typed while the text was being put back. Choose Apply my changes on top of the restored version first, or Discard changes. Nothing was changed.",
  /** Review change found the file changed on disk under unsaved edits, and the person chose to apply them on top. */
  diskApplied: (name: string) => `Your edits are now made to ${name} as it is on disk now, as an unsaved change. Nothing is saved yet: Review change shows every difference first.`,
  diskUnchanged: (name: string) => `${name} is still the text you started from, so there's nothing to apply. Press Review change again.`,
  diskUnreadable: (name: string) => `Code Hangar couldn't read ${name} again as it is now, so your changes stay as they were. Try again in a moment.`,
  diskConflict: (name: string, where: string) => `Your changes weren't applied to ${name}: ${where} of your text changed on disk too, so Code Hangar can't tell which to keep. Your text stays here as it is, unsaved. Follow the steps below.`,
  diskNothing: "Your text changed while Code Hangar was reading the file, so nothing was applied. Press Review change again.",
  draftSaved: (time: string) => `Draft saved ${time}`,
  draftSavedStatus: "Draft saved in Code Hangar. It isn't in the file yet: press Review change to save it to the file.",
  draftNothing: "No unsaved changes to save as a draft.",
  /** A kept draft Code Hangar couldn't read: it is never replaced or deleted unseen. */
  draftUnreadable: (name: string, reason: string) => `Code Hangar couldn't read the draft it keeps for ${name} (${reason}), so it won't save over it or delete it. What you type now isn't saved as a draft. Choose Edit text again to try reading it again.`,
  /** Edit text asked to read an unreadable draft again while unsaved text is here. */
  draftRereadNeedsNoChanges: (name: string) => `Code Hangar reads the draft it keeps for ${name} again only when nothing here is unsaved, so your changes can't replace it unseen. Save or discard your changes first, then choose Edit text again.`,
  draftNote: "While you type, Code Hangar saves your changes as a draft in its own folder, so they're kept if you close Code Hangar. The file changes only when you press Review change and save.",
  draftNoteNotKept: "Your changes stay here while Viewer is open, but they're not in the file until you press Review change and save them.",
  draftHelp: "Saves your unsaved changes as a draft in Code Hangar's data folder (Ctrl+S). The file itself doesn't change. Code Hangar also saves the draft on its own while you type.",
  draftWaiting: (name: string, time: string) => `Your unsaved changes to ${name} from ${time} are saved as a draft. They aren't in the file yet.`,
  draftContinued: (time: string) => `Your draft from ${time} is back. Review change saves it to the file; Discard changes goes back to the file's text.`,
  draftStale: "The file changed after this draft was saved. Review change shows every difference against the file as it is now.",
  draftDiscardQuestion: (name: string) => `Delete the draft of ${name}? Its changes were never saved to the file, so they can't be brought back. The file stays as it is.`,
  inProject: (name: string, project: string) => `${name} is in your project ${project}. You can read it here. To edit it or comment on it, open it in its project.`,
  checkFailed: (name: string) => `Code Hangar couldn't check whether ${name} is in one of your projects. You can read it; editing stays off.`,
  openInProjectHelp: "Open this file in its project, where its edits, previous versions and comments are kept.",
  saveOrDiscardFirst: "Save or discard your changes first."
} as const;

export { viewerExitQuestion } from "../standalone/standaloneRouting";

export const VIEWER_EDIT_REASONS = {
  checking: "Edit text turns on once Code Hangar has checked that this file isn't in one of your projects.",
  listUnavailable: VIEWER_COPY.listUnavailable,
  readOnly: "This file is marked read-only. To edit it, clear Read-only in the file's Properties, then open it again.",
  tooLong: "This file is longer than Code Hangar can edit here (2 MB).",
  private: "Code Hangar doesn't change private or protected files.",
  linkOrOnline: "This is a link or an online-only file, so Code Hangar won't change it.",
  edition: "This version of Code Hangar only reads files.",
  reading: "Code Hangar is still reading this file.",
  readingDraft: "Code Hangar is still reading the draft it keeps for this file. Edit text turns on once it has.",
  inProject: (project: string) => `This file is in your project ${project}. Open it there to edit it.`,
  checkFailed: "Code Hangar couldn't check whether this file is in one of your projects, so editing stays off.",
  /** Another tab's path differs only in letter case and has unsaved changes: it may be this same file. */
  caseTwin: (name: string) => `${name} is also open in another tab under a name that differs only in letter case, and it has unsaved changes there. It may be this same file, so edit it in one tab at a time: save or discard the changes in ${name} first.`
} as const;

/** Why Edit text is off for this Viewer file, or null when it can be turned on. Said before any typing. */
export function viewerEditReason(input: {
  mutationAvailable: boolean;
  resolved: boolean;
  listUnavailable: boolean;
  doc: StandaloneDocument | null;
  projectRoot?: string | null;
  checkFailed?: boolean;
  /** The draft Code Hangar keeps for this file is still being read: typing now could replace it unseen. */
  readingDraft?: boolean;
  /** The name of another tab (letter case aside, the same path) holding unsaved changes. */
  caseTwin?: string | null;
}): string | null {
  if (!input.mutationAvailable) return VIEWER_EDIT_REASONS.edition;
  if (input.projectRoot) return VIEWER_EDIT_REASONS.inProject(viewerFileName(input.projectRoot));
  if (input.listUnavailable) return VIEWER_EDIT_REASONS.listUnavailable;
  if (input.checkFailed) return VIEWER_EDIT_REASONS.checkFailed;
  if (!input.resolved) return VIEWER_EDIT_REASONS.checking;
  const doc = input.doc;
  if (!doc) return VIEWER_EDIT_REASONS.reading;
  const preview = doc.preview;
  if (preview.state === "blocked") {
    const reason = (preview.blockedReason ?? "").toLowerCase();
    return reason.includes("link") || reason.includes("online-only") ? VIEWER_EDIT_REASONS.linkOrOnline : VIEWER_EDIT_REASONS.private;
  }
  if (preview.state !== "ready") return doc.notEditableReason || VIEWER_EDIT_REASONS.private;
  if (doc.facts?.readOnlyAttribute) return VIEWER_EDIT_REASONS.readOnly;
  const encodingReason = viewerEncodingEditReason(doc.facts?.encoding ?? preview.textEncoding);
  if (encodingReason) return encodingReason;
  const size = doc.facts?.sizeBytes ?? preview.sizeBytes ?? 0;
  if (preview.truncated || size > VIEWER_EDIT_LIMIT_BYTES) return VIEWER_EDIT_REASONS.tooLong;
  if (preview.fileKind !== "text" && preview.fileKind !== "markdown") return doc.notEditableReason || VIEWER_EDIT_REASONS.private;
  if (!doc.editable) return doc.notEditableReason || VIEWER_EDIT_REASONS.private;
  if (input.caseTwin) return VIEWER_EDIT_REASONS.caseTwin(input.caseTwin);
  if (input.readingDraft) return VIEWER_EDIT_REASONS.readingDraft;
  return null;
}

/** What closing a tab with unsaved changes settled on. */
export type ViewerCloseOutcome =
  | { close: false }
  /** `text`: the text the person agreed to close. `discardStored`: delete its kept draft (Discard and close). */
  | { close: true; text: string; discardStored: boolean };

/**
 * Closing a tab with unsaved changes: they are saved as a draft, then the
 * person is asked. The answer covers only the text that was saved (or offered
 * for discarding): text typed after it is saved again and asked about again,
 * so "your changes are saved" is never said of text that isn't.
 */
export async function runViewerCloseFlow(input: {
  /** The tab's draft as it is now (read from the live state, not a render's copy). */
  currentDraft: () => ViewerDraft | undefined;
  /** Save the text as a draft; true when it was kept. */
  persist: (draft: ViewerDraft) => Promise<boolean>;
  /** Ask the person; `kept` says whether the text was saved as a draft. */
  confirm: (kept: boolean) => Promise<boolean>;
}): Promise<ViewerCloseOutcome> {
  let draft = input.currentDraft();
  while (draft && viewerDraftDirty(draft)) {
    const text = draft.text;
    const kept = await input.persist(draft);
    if (!await input.confirm(kept)) return { close: false };
    const now = input.currentDraft();
    if (now?.text === text) return { close: true, text, discardStored: !kept };
    // Typed after the draft was saved: that text isn't covered by the answer.
    draft = now;
  }
  // Changed back to the file's text meanwhile: nothing is unsaved, and a draft
  // already kept stays (it is never deleted for text the person didn't discard).
  return { close: true, text: draft?.text ?? "", discardStored: false };
}

/** What "Apply my changes on top of the restored version" ended with. */
export type ViewerApplyKeptOutcome =
  /** The person's edits were applied onto the restored text, as an unsaved draft of it. */
  | { status: "applied" }
  /** Nothing to apply: no kept text, no edits in it, or already refused for a conflict. */
  | { status: "nothing" }
  | { status: "unreadable" }
  /** The file isn't exactly what the put back wrote any more (or that isn't known): nothing applied. */
  | { status: "changed" }
  /** An edit meets a region the put back changed: nothing applied; `where` names the lines. */
  | { status: "conflict"; where: string };

/**
 * "Apply my changes on top of the restored version", on the person's choice
 * only: a three-way apply. The person's edits are the line differences
 * between the text they typed over (the draft's baseline) and their text;
 * they are applied onto the file as the put back left it, read again here,
 * and the result becomes an unsaved draft of it (draftRebase), so Review and
 * Save bind to the restored text and its hash. Refused, with the kept text
 * left exactly as it is, when the file is no longer what the put back wrote
 * (its hash) or when an edit overlaps a change the put back made (then only
 * copying or discarding is offered). The text used is the one in the editor
 * when the read returns, so nothing typed meanwhile is dropped.
 */
export async function runViewerApplyKeptOnRestored(input: {
  key: string;
  currentDraft: () => ViewerDraft | undefined;
  /** The file as it is now, in source mode. */
  readFile: () => Promise<StandaloneDocument>;
  dispatch: (action: ViewerAction) => void;
}): Promise<ViewerApplyKeptOutcome> {
  const waiting = (draft: ViewerDraft | undefined): draft is ViewerDraft => Boolean(draft?.afterPutBack && !draft.putBackConflict && viewerDraftDirty(draft));
  const start = input.currentDraft();
  if (!waiting(start)) return { status: "nothing" };
  // Bound to the text the put back wrote: without its hash there is nothing to bind to.
  if (!start.restoredHash) return { status: "changed" };
  const fresh = await input.readFile();
  if (!fresh.contentHash || fresh.preview.source == null) return { status: "unreadable" };
  // Discarded or saved meanwhile: there is nothing left to apply.
  const draft = input.currentDraft();
  if (!waiting(draft)) return { status: "nothing" };
  // Changed on disk after the put back: never apply onto text the person hasn't seen.
  if (fresh.contentHash !== draft.restoredHash) return { status: "changed" };
  const merged = viewerThreeWayApply(draft.baseline, draft.text, fresh.preview.source);
  if (merged.status === "conflict") {
    const where = viewerConflictWhere(merged.lines);
    input.dispatch({ type: "draftPutBackConflict", key: input.key, where, fromText: draft.text });
    return { status: "conflict", where };
  }
  input.dispatch({ type: "draftRebase", key: input.key, baseline: fresh.preview.source, baselineHash: fresh.contentHash, text: merged.text, fromText: draft.text });
  return { status: "applied" };
}

/** What "Apply my changes on top of the file as it is now" ended with. */
export type ViewerApplyOnDiskOutcome =
  /** The person's edits were made in the file's current text, as an unsaved draft bound to its hash. */
  | { status: "applied" }
  /** Nothing to apply: no unsaved edits, text kept after a put back, or the draft moved on while reading. */
  | { status: "nothing" }
  /** The file is still exactly the text the edits were typed over: Review change can go ahead as it is. */
  | { status: "unchanged" }
  | { status: "unreadable" }
  /** An edit meets lines that changed on disk too: nothing applied; `where` names the lines. */
  | { status: "conflict"; where: string };

/**
 * "Apply my changes on top of the file as it is now", offered when Review
 * change found the file changed on disk under unsaved edits. A three-way
 * apply on the person's choice only: their edits (the draft's baseline to
 * their text) are made in the file's current text, read again here, and the
 * result becomes an unsaved draft bound to that text's hash, so Review and
 * Save go through as usual and a later save is refused if the file changes
 * again. On a conflict nothing is applied and the draft stays exactly as it
 * was. Text kept after a put back is left to its own choice
 * (runViewerApplyKeptOnRestored). The text used is the one in the editor when
 * the read returns, so nothing typed meanwhile is dropped.
 */
export async function runViewerApplyOnTopOfDisk(input: {
  key: string;
  currentDraft: () => ViewerDraft | undefined;
  /** The file as it is now, in source mode. */
  readFile: () => Promise<StandaloneDocument>;
  dispatch: (action: ViewerAction) => void;
}): Promise<ViewerApplyOnDiskOutcome> {
  const waiting = (draft: ViewerDraft | undefined): draft is ViewerDraft => Boolean(draft && !draft.afterPutBack && viewerDraftDirty(draft));
  const start = input.currentDraft();
  if (!waiting(start)) return { status: "nothing" };
  const fresh = await input.readFile();
  if (!fresh.contentHash || fresh.preview.source == null) return { status: "unreadable" };
  const draft = input.currentDraft();
  // Discarded, saved or bound to other text meanwhile: there is nothing left to apply.
  if (!waiting(draft) || draft.baselineHash !== start.baselineHash) return { status: "nothing" };
  if (fresh.contentHash === draft.baselineHash) return { status: "unchanged" };
  const merged = viewerThreeWayApply(draft.baseline, draft.text, fresh.preview.source);
  if (merged.status === "conflict") return { status: "conflict", where: viewerConflictWhere(merged.lines) };
  input.dispatch({ type: "draftRebaseOnDisk", key: input.key, baseline: fresh.preview.source, baselineHash: fresh.contentHash, text: merged.text, fromText: draft.text, fromBaselineHash: draft.baselineHash });
  return { status: "applied" };
}

type Confirm = (message: string, options?: { confirmLabel?: string; cancelLabel?: string; tone?: "primary" | "danger"; acknowledgeLabel?: string }) => Promise<boolean>;

function tabPreview(tab: ViewerTab): FilePreview | null {
  return tab.doc?.preview ?? tab.firstFrame ?? null;
}

/**
 * Viewer: one file or folder opened from outside your projects. It replaces the
 * workspace while open and never changes it, and nothing it does is added to
 * Code Hangar's list: no project, scan, search text, Recent item or comment.
 */
export default function StandaloneDocumentView({
  viewer,
  mutationAvailable,
  requestConfirm,
  setStatusText,
  onExit,
  onOpenAnotherFile,
  onAddFolderToProjects,
  onOpenInProject,
  api = defaultApi,
  initialStoredDrafts
}: {
  viewer: StandaloneSessionHandle;
  mutationAvailable: boolean;
  requestConfirm: Confirm;
  setStatusText: (value: string) => void;
  onExit: () => void;
  onOpenAnotherFile: () => void;
  onAddFolderToProjects: (folder: string) => void;
  /** Opens a file that turned out to be in one of your projects in that project. */
  onOpenInProject?: (path: string) => void;
  api?: StandaloneApi;
  /** Drafts already read, per file key (a first frame for tests); every other file's draft is read on open. */
  initialStoredDrafts?: Record<string, StandaloneDraft | null>;
}) {
  const session = viewer.session;
  const tab = viewerActiveTab(session);
  const place = viewerActivePlace(session);
  const [saving, setSaving] = useState(false);
  // Files whose editor is held read-only while a close or a put back settles,
  // so nothing typed meanwhile can be dropped by it (a count per file).
  const [heldEditors, setHeldEditors] = useState<ViewerHolds>({});
  const holdEditor = useCallback((key: string) => takeViewerHold(setHeldEditors, key), []);
  // The text each file's put back started from (see viewerPutBackKeepsTyping).
  const putBackStartRef = useRef<Record<string, string | undefined>>({});
  const [addOpen, setAddOpen] = useState(false);
  const [versionsRevision, setVersionsRevision] = useState(0);
  // Drafts (soft saves) kept in Code Hangar's data folder, read once per file.
  // undefined: not read yet; null: none; "unreadable": the read failed, so
  // nothing may save over or delete what is there.
  const [storedDrafts, setStoredDrafts] = useState<Record<string, StandaloneDraft | null | typeof DRAFT_UNREADABLE>>(() => ({ ...initialStoredDrafts }));
  // The same "unreadable" marks, for the draft save and forget steps.
  const draftUnreadableRef = useRef(new Set<string>());
  // Files whose kept draft is being read right now: nothing may save over it
  // or delete it until the read settles (or times out as unreadable).
  const draftPendingRef = useRef(new Set<string>());
  // The newest read of each file's draft: an older read's answer is ignored.
  const draftReadTokenRef = useRef<Record<string, number>>({});
  const [draftSavedAt, setDraftSavedAt] = useState<Record<string, string>>({});
  const draftReadRef = useRef(new Set<string>());
  const draftAppliedRef = useRef(new Set<string>());
  const draftOnDiskRef = useRef(new Set<string>());
  // Bumped by a save to the file or a discard, so a draft save still on its
  // way can't bring back a draft that was just settled.
  const draftGenerationRef = useRef<Record<string, number>>({});
  // The newest draft save started per file (see keepViewerDraft).
  const draftStartedRef = useRef<Record<string, number>>({});
  // A draft continued from an older text of the file keeps the hash it was
  // made from, so the warning that the file changed after it was saved
  // survives every autosave and the next opening.
  const draftBaseRef = useRef<Record<string, string>>({});
  // The stamp (savedAt) of the kept draft this Viewer read and continued, or
  // last kept itself. A real save passes it, and only that draft is deleted:
  // a draft never read, unreadable, or changed since is the person's and stays.
  // Restored after a crash-screen Reopen (viewerRecoveryStore), so a save
  // still deletes the draft this Viewer kept before the display error.
  const draftStampRef = useRef<Record<string, string>>(viewerDraftStampsAfterReopen());
  const draftBase = useCallback((key: string, current: string) => viewerDraftBase(draftBaseRef.current[key], current), []);
  // Why this file's old copy is in Code Hangar's folder although the person
  // keeps copies next to their files (a folder AI tools load by themselves).
  const [oldCopyNote, setOldCopyNote] = useState<{ key: string; text: string } | null>(null);
  const surfaceRef = useRef<HTMLElement>(null);
  const findRef = useRef<ReaderFindHandle>(null);
  const linkRequestRef = useRef(0);
  const { dispatch } = viewer;

  const preview = tab ? tabPreview(tab) : null;
  const doc = tab?.doc ?? null;
  const draft = tab && session ? session.drafts[tab.key] : undefined;
  const lastSaved = tab && session ? session.lastSaved[tab.key] : undefined;
  const editOn = Boolean(tab && session?.editOn[tab.key]);
  const listUnavailable = Boolean(session?.listUnavailable);
  // Editing waits for the kept draft to be read, so nothing typed can replace it unseen.
  const readingDraft = Boolean(tab && mutationAvailable && doc?.preview.state === "ready" && storedDrafts[tab.key] === undefined);
  // A tab whose path differs only in letter case may be this same file, with one kept draft for both.
  const caseTwin = tab ? viewerCaseTwinEditing(session, tab.key) : null;
  const editReason = tab ? viewerEditReason({ mutationAvailable, resolved: tab.resolved, listUnavailable, doc, projectRoot: tab.projectRoot, checkFailed: tab.checkFailed, readingDraft, caseTwin: caseTwin?.name ?? null }) : null;
  const editorHeld = Boolean(tab && viewerEditorHeld(heldEditors, tab.key));
  const stateRef = viewer.stateRef;
  const liveSession = useCallback(() => stateRef.current.session, [stateRef]);
  /** A file's draft as it is now: an await may have outlived the render that started it. */
  const liveDraft = useCallback((key: string) => liveSession()?.drafts[key], [liveSession]);
  const allResolved = Boolean(session && session.tabs.every((candidate) => candidate.resolved)) && !listUnavailable;

  // A draft starts from the exact text and hash Source mode read.
  useEffect(() => {
    if (!tab || tab.mode !== "edit" || !doc || draft) return;
    if (doc.preview.mode !== "source" || !doc.contentHash || doc.preview.source == null) return;
    dispatch({ type: "draftStart", key: tab.key, baseline: doc.preview.source, baselineHash: doc.contentHash });
  }, [dispatch, doc, draft, tab]);

  // A draft left by a close or a crash is read once per file, from Code
  // Hangar's data folder. Nothing is read from or written to the file here.
  const docReady = doc?.preview.state === "ready";
  useEffect(() => {
    if (!tab || !mutationAvailable || !docReady || draftReadRef.current.has(tab.key)) return;
    const { key, path, name } = tab;
    draftReadRef.current.add(key);
    const token = (draftReadTokenRef.current[key] ?? 0) + 1;
    draftReadTokenRef.current[key] = token;
    draftPendingRef.current.add(key);
    // Only the newest read of this file's draft may settle it.
    const settle = () => {
      if (draftReadTokenRef.current[key] !== token) return false;
      draftPendingRef.current.delete(key);
      return true;
    };
    readDraftWithin(() => api.draftRead(path))
      .then((stored) => {
        if (!settle()) return;
        draftUnreadableRef.current.delete(key);
        // Only a read that succeeded says whether a draft is on disk. A
        // draft held back (kept under the drive letter, file doesn't match)
        // isn't this file's own draft: typing keeps a new one beside it.
        if (stored && !viewerDraftHeldBack(stored)) draftOnDiskRef.current.add(key);
        else draftOnDiskRef.current.delete(key);
        setStoredDrafts((current) => ({ ...current, [key]: stored ?? null }));
      })
      .catch((error) => {
        if (!settle()) return;
        // Never "no draft": the draft there may be the only copy of what was
        // typed. A read that hangs ends here too, and its late answer is ignored.
        draftUnreadableRef.current.add(key);
        setStoredDrafts((current) => ({ ...current, [key]: DRAFT_UNREADABLE }));
        setStatusText(VIEWER_COPY.draftUnreadable(name, viewerErrorText(error)));
      });
    // readingDraft: a dropped read (unreadable, or a case twin's stale copy) is read again.
  }, [api, docReady, mutationAvailable, readingDraft, setStatusText, tab]);

  const bumpDraftGeneration = useCallback((key: string) => {
    draftGenerationRef.current[key] = (draftGenerationRef.current[key] ?? 0) + 1;
  }, []);

  /** Whether this file's kept draft has been read (or found unreadable), so what is there is known. */
  const draftReadSettled = useCallback((key: string) => draftReadRef.current.has(key) && !draftPendingRef.current.has(key), []);

  /** Read this file's kept draft again, from scratch: an older read's answer is ignored. */
  const resetDraftRead = useCallback((key: string) => {
    draftReadRef.current.delete(key);
    draftPendingRef.current.delete(key);
    draftReadTokenRef.current[key] = (draftReadTokenRef.current[key] ?? 0) + 1;
    setDraftStamp(draftStampRef, key, null);
  }, []);

  /** Save the draft of one file in Code Hangar's data folder. The file itself never changes. */
  const persistDraft = useCallback(async (key: string, path: string, baseHash: string, text: string, announce: boolean) => {
    // A kept draft not read yet, or that couldn't be read, is never saved over.
    if (!draftReadSettled(key) || draftUnreadableRef.current.has(key)) return false;
    try {
      // Saved to the file or discarded meanwhile: this draft has no job left.
      const savedAt = await keepViewerDraft({ generation: draftGenerationRef.current, started: draftStartedRef.current }, key, () => api.draftSave(path, baseHash, text), () => api.draftDiscard(path));
      if (savedAt === null) return false;
      draftOnDiskRef.current.add(key);
      setDraftStamp(draftStampRef, key, savedAt);
      // This text is now kept: closing Code Hangar doesn't ask about it.
      dispatch({ type: "draftKept", key, text });
      setDraftSavedAt((current) => ({ ...current, [key]: savedAt }));
      if (announce) setStatusText(VIEWER_COPY.draftSavedStatus);
      return true;
    } catch (error) {
      setStatusText(viewerErrorText(error));
      return false;
    }
  }, [api, dispatch, draftReadSettled, setStatusText]);

  /**
   * Forget a file's draft: in Code Hangar's data folder, then here. True only
   * when Code Hangar deleted it; on false the draft is still kept, and the
   * status line says why when the delete failed.
   */
  const forgetStoredDraft = useCallback(async (key: string, path: string): Promise<boolean> => {
    bumpDraftGeneration(key);
    // A kept draft not read yet, or that couldn't be read, is never deleted unseen.
    if (!draftReadSettled(key) || draftUnreadableRef.current.has(key)) return false;
    try {
      await api.draftDiscard(path);
    } catch (error) {
      setStatusText(viewerErrorText(error));
      return false;
    }
    draftOnDiskRef.current.delete(key);
    delete draftBaseRef.current[key];
    setDraftStamp(draftStampRef, key, null);
    setStoredDrafts((current) => ({ ...current, [key]: null }));
    setDraftSavedAt((current) => {
      if (!(key in current)) return current;
      const next = { ...current };
      delete next[key];
      return next;
    });
    return true;
  }, [api, bumpDraftGeneration, draftReadSettled, setStatusText]);

  const storedEntry = tab ? storedDrafts[tab.key] : undefined;
  const stored = storedEntry === DRAFT_UNREADABLE ? null : storedEntry;
  const storedWaiting = Boolean(tab && stored && !draftAppliedRef.current.has(tab.key));
  // A draft that may be another drive's waits for the person's choice, and
  // never stops this file's own typing from being kept as its own draft.
  const storedHeldBack = viewerDraftHeldBack(stored);

  // Typing is saved as the file's draft once it pauses; text typed back to the
  // file's own text leaves nothing unsaved, so its draft goes. This runs before
  // a waiting draft is brought back below, so that draft is never overwritten.
  const draftKey = tab?.key ?? null;
  const draftPath = tab?.path ?? null;
  const draftText = draft?.text;
  const draftBaseline = draft?.baseline;
  const draftBaselineHash = draft?.baselineHash;
  const draftsRead = draftKey !== null && storedDrafts[draftKey] !== undefined;
  const draftUnreadable = draftKey !== null && storedDrafts[draftKey] === DRAFT_UNREADABLE;
  // While another tab that may be this file holds unsaved changes, this tab
  // neither saves nor deletes the draft they may share.
  const caseTwinHolds = caseTwin !== null;
  useEffect(() => {
    if (!mutationAvailable || draftKey === null || draftPath === null || draftText === undefined || !draftBaselineHash) return;
    if (caseTwinHolds) return;
    const step = viewerDraftStep({ read: draftsRead, unreadable: draftUnreadable, waiting: storedWaiting && !storedHeldBack, dirty: draftText !== draftBaseline, onDisk: draftOnDiskRef.current.has(draftKey) });
    if (step === "forget") void forgetStoredDraft(draftKey, draftPath);
    if (step !== "save") return;
    let pending = true;
    const save = () => {
      pending = false;
      void persistDraft(draftKey, draftPath, draftBase(draftKey, draftBaselineHash), draftText, false);
    };
    const timer = window.setTimeout(save, VIEWER_DRAFT_DELAY_MS);
    return () => {
      window.clearTimeout(timer);
      // Switching tabs ends this timer even though its file is still open.
      // Keep only the edit it covered, using the current state after navigation.
      const open = liveSession();
      const latest = open?.drafts[draftKey];
      if (pending && open && open.activeKey !== draftKey && latest?.text === draftText
        && latest.baselineHash === draftBaselineHash && latest.kept !== draftText && !viewerCaseTwinEditing(open, draftKey)) save();
    };
  }, [caseTwinHolds, draftBase, draftBaseline, draftBaselineHash, draftKey, draftPath, draftText, draftUnreadable, draftsRead, forgetStoredDraft, liveSession, mutationAvailable, persistDraft, storedHeldBack, storedWaiting]);

  // When another tab that may be this file stops holding unsaved changes, the
  // shared draft read here while it held them may since have been saved to the
  // file or discarded: read it again rather than bring back a stale copy.
  const caseTwinHeldRef = useRef<Record<string, boolean>>({});
  // Keys whose stale read is being dropped: the effect below must not apply it
  // in the same commit, before the drop reaches state.
  const twinRereadRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    if (!tab) return;
    const key = tab.key;
    const held = caseTwinHeldRef.current[key] ?? false;
    caseTwinHeldRef.current[key] = caseTwinHolds;
    if (!held || caseTwinHolds) return;
    if (draftAppliedRef.current.has(key) || viewerDraftDirty(draft)) return;
    if (storedDrafts[key] === undefined) return;
    twinRereadRef.current.add(key);
    resetDraftRead(key);
    setStoredDrafts((current) => {
      const next = { ...current };
      delete next[key];
      return next;
    });
  }, [caseTwinHolds, draft, resetDraftRead, storedDrafts, tab]);

  // Edit text continues a waiting draft where it was left.
  useEffect(() => {
    if (tab && twinRereadRef.current.has(tab.key)) {
      // The stale read is still in this render; once it is gone, a fresh read follows.
      if (storedEntry === undefined) twinRereadRef.current.delete(tab.key);
      return;
    }
    if (!tab || !stored || !draft || draftAppliedRef.current.has(tab.key)) return;
    // A draft that may be another drive's is never mixed in on its own.
    if (viewerDraftHeldBack(stored)) return;
    // Nor while another tab that may be this file holds unsaved changes: the
    // draft read here may be that tab's.
    if (caseTwinHolds) return;
    draftAppliedRef.current.add(tab.key);
    // Editing stays off until the kept draft is read, and a draft that couldn't
    // be read is read again only when nothing is unsaved (setMode), so nobody
    // types over a draft they haven't seen. Unsaved text here before the read
    // can only be text Reopen brought back after a display error: it already
    // continued this draft, so it stays and becomes the draft.
    if (viewerDraftDirty(draft)) return;
    // Made from an older text of the file: later saves of this draft keep
    // that older hash, so the file-changed warning isn't lost (V8).
    const continuedFrom = viewerContinuedDraftBase(stored.baseHash, draft.baselineHash);
    if (continuedFrom) draftBaseRef.current[tab.key] = continuedFrom;
    if (stored.text !== draft.text) dispatch({ type: "draftChange", key: tab.key, text: stored.text });
    // The draft brought back is already saved in Code Hangar's data folder.
    dispatch({ type: "draftKept", key: tab.key, text: stored.text });
    setDraftStamp(draftStampRef, tab.key, stored.savedAt);
    setDraftSavedAt((current) => ({ ...current, [tab.key]: stored.savedAt }));
    setStatusText(VIEWER_COPY.draftContinued(shortTime(stored.savedAt)));
  }, [caseTwinHolds, dispatch, draft, setStatusText, stored, storedEntry, tab]);

  // Scroll to the section a followed link asked for, once its document is shown.
  useEffect(() => {
    if (tab?.pendingFragment == null || !doc || tab.mode !== "rendered" || doc.preview.mode !== "rendered") return;
    const fragment = tab.pendingFragment;
    const key = tab.key;
    const frame = requestAnimationFrame(() => {
      const root = surfaceRef.current?.querySelector<HTMLElement>(".markdown-preview");
      if (root && !scrollToMarkdownFragment(root, fragment)) setStatusText(`Opened ${tab.name}, but it has no section called #${fragment}.`);
      dispatch({ type: "fragmentShown", key });
    });
    return () => cancelAnimationFrame(frame);
  }, [dispatch, doc, setStatusText, tab]);

  const setMode = useCallback(async (mode: ViewerMode) => {
    if (!tab) return;
    if (mode === "edit") {
      if (editReason) {
        setStatusText(editReason);
        return;
      }
      // A kept draft that couldn't be read is read again, but never while
      // unsaved text is here: that text would win over the draft unseen.
      if (storedDrafts[tab.key] === DRAFT_UNREADABLE && viewerDraftDirty(draft)) {
        setStatusText(VIEWER_COPY.draftRereadNeedsNoChanges(tab.name));
      } else if (storedDrafts[tab.key] === DRAFT_UNREADABLE) {
        const key = tab.key;
        resetDraftRead(key);
        setStoredDrafts((current) => {
          const next = { ...current };
          delete next[key];
          return next;
        });
      }
      if (!session?.editOn[tab.key]) {
        const ok = await requestConfirm(VIEWER_COPY.editQuestion(tab.name), { confirmLabel: "Turn on editing", cancelLabel: "Cancel" });
        if (!ok) return;
        dispatch({ type: "editOn", key: tab.key });
      }
    }
    dispatch({ type: "setMode", key: tab.key, mode });
  }, [dispatch, draft, editReason, requestConfirm, resetDraftRead, session, setStatusText, storedDrafts, tab]);

  /** Ctrl+S and Save draft: keep the unsaved changes now. The file itself doesn't change. */
  const saveDraftNow = useCallback(async () => {
    if (!tab || !draft || !mutationAvailable) return;
    if (!viewerDraftDirty(draft)) {
      setStatusText(VIEWER_COPY.draftNothing);
      return;
    }
    await persistDraft(tab.key, tab.path, draftBase(tab.key, draft.baselineHash), draft.text, true);
  }, [draft, draftBase, mutationAvailable, persistDraft, setStatusText, tab]);

  /** The real save: after review, the text goes into the file and the text from before is kept next to it. */
  const saveToFile = useCallback(async (reviewedAfterHash: string) => {
    if (!tab || !draft) return false;
    setSaving(true);
    // A write to the file holds off closing Code Hangar (tray Exit included) until it ends.
    let releaseWrite: (() => void) | undefined;
    try {
      releaseWrite = beginFileWrite(`Saving ${tab.name}`);
      // Only the draft this Viewer read and continued (or kept itself) may be
      // deleted by the save; a draft not read yet or unreadable never is.
      const key = tab.key;
      const continued = draftReadSettled(key) && !draftUnreadableRef.current.has(key) ? draftStampRef.current[key] ?? null : null;
      const result = await api.save(tab.path, draft.text, draft.baselineHash, reviewedAfterHash, continued);
      bumpDraftGeneration(key);
      delete draftBaseRef.current[key];
      setDraftStamp(draftStampRef, key, null);
      if (result.draftKept) {
        // Code Hangar still keeps a draft of this file that wasn't the one
        // continued here: it is the person's text. One that couldn't be read
        // stays marked so; any other is read again and waits to be continued.
        if (!draftUnreadableRef.current.has(key)) {
          resetDraftRead(key);
          draftAppliedRef.current.delete(key);
          setStoredDrafts((current) => {
            const next = { ...current };
            delete next[key];
            return next;
          });
        }
      } else {
        // The file holds the text now; Code Hangar deleted its draft.
        draftOnDiskRef.current.delete(key);
        setStoredDrafts((current) => ({ ...current, [key]: null }));
      }
      dispatch({ type: "saved", key: tab.key, content: draft.text, afterHash: result.afterHash, oldCopyHash: result.oldCopyHash, oldCopyName: result.oldCopyName, oldCopyLocation: result.oldCopyLocation ?? null });
      setVersionsRevision((value) => value + 1);
      setOldCopyNote(result.oldCopyNote ? { key: tab.key, text: result.oldCopyNote } : null);
      setStatusText(result.message || VIEWER_COPY.saved(result.oldCopyName ?? null, result.oldCopyLocation ?? null));
      return true;
    } catch (error) {
      setStatusText(viewerErrorText(error));
      return false;
    } finally {
      releaseWrite?.();
      setSaving(false);
    }
  }, [api, bumpDraftGeneration, dispatch, draft, draftReadSettled, resetDraftRead, setStatusText, tab]);

  /**
   * After a put back the file changed under a draft that may still be kept in
   * Code Hangar's data folder: it is never deleted, and is read again so it
   * waits to be continued (V1).
   */
  const keepDraftAfterPutBack = useCallback((key: string) => {
    resetDraftRead(key);
    draftAppliedRef.current.delete(key);
    setStoredDrafts((current) => {
      if (!(key in current)) return current;
      const next = { ...current };
      delete next[key];
      return next;
    });
  }, [resetDraftRead]);

  /**
   * After a put back: true when text was typed while it ran (from `startText`,
   * what the editor held when it began). That text is kept, never replaced by
   * the text put back, and the person is told; the document is read again.
   */
  const keptTypingAfterPutBack = useCallback((key: string, name: string, startText: string | undefined, restoredHash: string) => {
    if (!viewerPutBackKeepsTyping(startText, liveDraft(key))) return false;
    dispatch({ type: "restored", key, keepDraft: true, restoredHash });
    setStatusText(VIEWER_COPY.typedDuringPutBack(name));
    return true;
  }, [dispatch, liveDraft, setStatusText]);

  /** A write to the file: its buttons wait, and closing Code Hangar (tray Exit included) waits until it ends. */
  const writingFile = useCallback(async <T,>(write: () => Promise<T>): Promise<T> => {
    setSaving(true);
    let releaseWrite: (() => void) | undefined;
    try {
      releaseWrite = beginFileWrite("Putting back an earlier version of the file open in Viewer");
      return await write();
    } finally {
      releaseWrite?.();
      setSaving(false);
    }
  }, []);

  /** What a put back of this file ended with, said and applied while its editor is still held. */
  const settlePutBack = useCallback((key: string, name: string, outcome: ViewerPutBackOutcome<StandaloneSaveResult>, done: string) => {
    if (outcome.status === "cancelled") return;
    if (outcome.status === "failed") {
      setStatusText(viewerErrorText(outcome.error));
      return;
    }
    setVersionsRevision((value) => value + 1);
    if (outcome.keptTyping) {
      // Typed while it ran: kept, never replaced, and the person chooses what next.
      dispatch({ type: "restored", key, keepDraft: true, restoredHash: outcome.result.afterHash });
      setStatusText(VIEWER_COPY.typedDuringPutBack(name));
      return;
    }
    dispatch({ type: "restored", key });
    keepDraftAfterPutBack(key);
    setStatusText(outcome.result.message || done);
  }, [dispatch, keepDraftAfterPutBack, setStatusText]);

  /**
   * "Apply my changes on top of the restored version": the text kept after a
   * put back becomes an unsaved draft of the file as it is now, read again
   * here with its hash, so Review and Save work as usual and a later save is
   * refused if the file changes again. Only on the person's choice.
   */
  const applyKeptOnRestored = useCallback(async () => {
    if (!tab) return;
    const { key, name, path } = tab;
    try {
      const outcome = await runViewerApplyKeptOnRestored({ key, currentDraft: () => liveDraft(key), readFile: () => api.open(path, "source", false), dispatch });
      if (outcome.status === "unreadable") setStatusText(VIEWER_COPY.keptAfterPutBackUnreadable(name));
      if (outcome.status === "changed") setStatusText(VIEWER_COPY.keptAfterPutBackChanged(name));
      if (outcome.status === "conflict") setStatusText(VIEWER_COPY.keptAfterPutBackConflict(name, outcome.where));
      if (outcome.status !== "applied") return;
      // Kept from now on against the restored text, not an older one.
      delete draftBaseRef.current[key];
      setStatusText(VIEWER_COPY.keptAfterPutBackApplied(name));
    } catch (error) {
      setStatusText(viewerErrorText(error));
    }
  }, [api, dispatch, liveDraft, setStatusText, tab]);

  /**
   * "Apply my changes on top of the file as it is now", after Review change
   * found the file changed on disk: the edits are made in the current text,
   * as an unsaved draft bound to its hash, so Review and Save go on as usual.
   */
  const applyOnTopOfDisk = useCallback(async (): Promise<ApplyOnTopResult> => {
    if (!tab) return { applied: false, message: VIEWER_COPY.diskNothing };
    const { key, name, path } = tab;
    try {
      const outcome = await runViewerApplyOnTopOfDisk({ key, currentDraft: () => liveDraft(key), readFile: () => api.open(path, "source", false), dispatch });
      if (outcome.status === "applied") {
        // Kept from now on against the text on disk now, not an older one.
        delete draftBaseRef.current[key];
        setStatusText(VIEWER_COPY.diskApplied(name));
        return { applied: true, message: VIEWER_COPY.diskApplied(name) };
      }
      if (outcome.status === "conflict") return { applied: false, message: VIEWER_COPY.diskConflict(name, outcome.where) };
      if (outcome.status === "unchanged") return { applied: false, message: VIEWER_COPY.diskUnchanged(name) };
      if (outcome.status === "unreadable") return { applied: false, message: VIEWER_COPY.diskUnreadable(name) };
      return { applied: false, message: VIEWER_COPY.diskNothing };
    } catch (error) {
      return { applied: false, message: viewerErrorText(error) };
    }
  }, [api, dispatch, liveDraft, setStatusText, tab]);

  /** After a refused apply: the person's whole text, to the clipboard. Nothing is saved or changed. */
  const copyKeptText = useCallback(async () => {
    if (!tab) return;
    const text = liveDraft(tab.key)?.text;
    if (text == null) return;
    try {
      if (!navigator.clipboard?.writeText) throw new Error("Clipboard unavailable");
      await navigator.clipboard.writeText(text);
      setStatusText(VIEWER_COPY.keptAfterPutBackCopied(tab.name));
    } catch {
      setStatusText(VIEWER_COPY.keptAfterPutBackCopyFailed);
    }
  }, [liveDraft, setStatusText, tab]);

  const openOldCopiesFolder = useCallback(async (path: string) => {
    try {
      await api.oldCopiesFolderOpen(path);
    } catch (error) {
      setStatusText(viewerErrorText(error));
    }
  }, [api, setStatusText]);

  const undoLastSave = useCallback(async () => {
    if (!tab || !lastSaved) return;
    // Putting back the saved text would drop what was typed since: never without asking.
    if (viewerDraftDirty(draft)) {
      setStatusText(VIEWER_COPY.saveOrDiscardFirst);
      return;
    }
    // The editor stays read-only from the question to the end, and what it
    // held when the put back began is remembered (runViewerPutBackFlow).
    const { key, name } = tab;
    await runViewerPutBackFlow({
      hold: () => holdEditor(key),
      currentDraft: () => liveDraft(key),
      confirm: () => requestConfirm(VIEWER_COPY.undoQuestion(lastSaved.oldCopyName), { confirmLabel: "Put back", cancelLabel: "Cancel" }),
      // notas.old.md is the newest old copy; the undo refuses if it or the file changed since.
      putBack: () => writingFile(() => api.oldCopyRestore(tab.path, 1, lastSaved.oldCopyHash, lastSaved.afterHash, lastSaved.oldCopyLocation ?? null)),
      settle: (outcome) => settlePutBack(key, name, outcome, "Put back the text from before your last save. The text it replaced is kept as a new old copy.")
    });
  }, [draft, holdEditor, lastSaved, liveDraft, requestConfirm, setStatusText, settlePutBack, tab, writingFile, api]);

  const discardDraft = useCallback(async () => {
    if (!tab || !viewerDraftDirty(draft)) return;
    if (!await requestConfirm(VIEWER_COPY.discardQuestion(tab.name), { confirmLabel: "Discard changes", cancelLabel: "Keep editing", tone: "danger" })) return;
    dispatch({ type: "draftDiscard", key: tab.key });
    // On false the draft is still kept in Code Hangar, and the status line says why.
    await forgetStoredDraft(tab.key, tab.path);
  }, [dispatch, draft, forgetStoredDraft, requestConfirm, tab]);

  /** A waiting draft the person doesn't want: deleted from Code Hangar's data folder. */
  const deleteWaitingDraft = useCallback(async () => {
    if (!tab || !stored) return;
    if (!await requestConfirm(VIEWER_COPY.draftDiscardQuestion(tab.name), { confirmLabel: "Delete draft", cancelLabel: "Keep it", tone: "danger" })) return;
    draftAppliedRef.current.add(tab.key);
    // Deleted only when Code Hangar says so: otherwise it still waits, and the status line says why.
    if (!await forgetStoredDraft(tab.key, tab.path)) {
      draftAppliedRef.current.delete(tab.key);
      return;
    }
    setStatusText(`Deleted the draft of ${tab.name}. The file stays as it is.`);
  }, [forgetStoredDraft, requestConfirm, setStatusText, stored, tab]);

  /**
   * "Continue this draft anyway": the person chose a draft kept under the
   * drive letter although the file isn't its text. It moves to this file's
   * drive (copied, checked, then the older one removed) and keeps the hash it
   * started from, so the file-changed note stays. Never over typed text.
   */
  const continueOlderDraft = useCallback(async () => {
    if (!tab || !stored) return;
    if (viewerDraftDirty(draft)) {
      setStatusText(VIEWER_COPY.saveOrDiscardFirst);
      return;
    }
    try {
      const moved = await api.draftContinueOlder(tab.path);
      draftOnDiskRef.current.add(tab.key);
      setStoredDrafts((current) => ({ ...current, [tab.key]: moved }));
      if (tab.mode !== "edit") await setMode("edit");
    } catch (error) {
      setStatusText(viewerErrorText(error));
    }
  }, [api, draft, setMode, setStatusText, stored, tab]);

  /** Delete a draft kept under the drive letter, only after asking. */
  const deleteOlderDraft = useCallback(async () => {
    if (!tab || !stored) return;
    if (!await requestConfirm(VIEWER_COPY.draftOtherDriveDeleteQuestion(tab.name), { confirmLabel: "Delete draft", cancelLabel: "Keep it", tone: "danger" })) return;
    try {
      await api.draftDeleteOlder(tab.path);
      setStoredDrafts((current) => ({ ...current, [tab.key]: null }));
      setStatusText(`Deleted the older draft. ${tab.name} stays as it is.`);
    } catch (error) {
      setStatusText(viewerErrorText(error));
    }
  }, [api, requestConfirm, setStatusText, stored, tab]);

  const editor: EditorBinding | undefined = useMemo(() => {
    if (!tab) return undefined;
    return {
      available: editReason === null,
      draft: draft?.text ?? null,
      baseline: draft?.baseline ?? null,
      // Read-only while a save, a close or a put back of this file settles.
      saving: saving || editorHeld,
      dirty: viewerDraftDirty(draft),
      canUndo: viewerUndoAvailable(lastSaved, draft),
      onChange: (value: string) => dispatch({ type: "draftChange", key: tab.key, text: value }),
      onSave: saveToFile,
      onRevert: () => void discardDraft(),
      onUndo: () => void undoLastSave(),
      review: (text: string) => {
        if (!draft) return Promise.reject(new Error("Code Hangar is still reading this file. Try again in a moment."));
        // Text kept after a put back is bound to the text it replaced: the person chooses first.
        if (draft.afterPutBack) return Promise.reject(new Error(VIEWER_COPY.keptAfterPutBackSaveBlocked));
        return api.review(tab.path, text, draft.baselineHash);
      },
      // Offered when Review change finds the file changed on disk: never for text kept after a put back.
      applyOnTopOfDisk: draft?.afterPutBack ? undefined : () => applyOnTopOfDisk(),
      pendingReason: editReason,
      savedNotice: VIEWER_COPY.saved(lastSaved?.oldCopyName ?? null, lastSaved?.oldCopyLocation ?? null),
      draftNote: mutationAvailable ? VIEWER_COPY.draftNote : VIEWER_COPY.draftNoteNotKept
    };
  }, [api, applyOnTopOfDisk, discardDraft, dispatch, draft, editReason, editorHeld, lastSaved, mutationAvailable, saveToFile, saving, tab, undoLastSave]);

  const closeTab = useCallback(async (target: ViewerTab) => {
    const openDraft = liveDraft(target.key) ?? session?.drafts[target.key];
    if (viewerDraftDirty(openDraft) && openDraft) {
      // The editor stays read-only until the close settles, and the answer
      // covers only the text that was saved as a draft (runViewerCloseFlow).
      const closes = await withViewerEditorHold(() => holdEditor(target.key), async () => {
        const outcome = await runViewerCloseFlow({
          currentDraft: () => liveDraft(target.key),
          // Unsaved changes are saved as a draft first, so closing loses nothing.
          persist: async (targetDraft) => mutationAvailable && await persistDraft(target.key, target.path, draftBase(target.key, targetDraft.baselineHash), targetDraft.text, false),
          confirm: (saved) => requestConfirm(saved ? VIEWER_COPY.closeQuestion(target.name) : VIEWER_COPY.discardQuestion(target.name), saved
            ? { confirmLabel: "Close", cancelLabel: "Keep editing" }
            : { confirmLabel: "Discard and close", cancelLabel: "Keep editing", tone: "danger" })
        });
        if (!outcome.close) return false;
        const kept = !outcome.discardStored;
        // Before the read is reset, so a draft not read yet is never deleted.
        if (!kept) await forgetStoredDraft(target.key, target.path);
        // Never close over text the answer didn't cover.
        const now = liveDraft(target.key);
        if (viewerDraftDirty(now) && now?.text !== outcome.text) {
          setStatusText(VIEWER_COPY.closeKeptOpen(target.name));
          return false;
        }
        // A closed tab starts over from the file; its draft waits to be continued.
        resetDraftRead(target.key);
        draftAppliedRef.current.delete(target.key);
        setStoredDrafts((current) => {
          const next = { ...current };
          delete next[target.key];
          return next;
        });
        return true;
      });
      if (!closes) return;
    }
    dispatch({ type: "close", key: target.key });
  }, [dispatch, draftBase, forgetStoredDraft, holdEditor, liveDraft, mutationAvailable, persistDraft, requestConfirm, resetDraftRead, session, setStatusText]);

  const onSurfaceKeyDown = useCallback((event: KeyboardEvent<HTMLElement>) => {
    if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.key.toLowerCase() !== "s") return;
    if (tab?.mode !== "edit" || !draft) return;
    event.preventDefault();
    void saveDraftNow();
  }, [draft, saveDraftNow, tab]);

  const openEntry = useCallback((entry: StandaloneFolderEntry) => {
    if (!place || !entry.openable || entry.kind !== "file") return;
    viewer.openFile(entry.path, place.root);
  }, [place, viewer]);

  const expand = useCallback((relativePath: string) => {
    if (place) viewer.expand(place.key, relativePath);
  }, [place, viewer]);

  const followLink = useCallback(async (target: string) => {
    if (!tab || !place) return;
    const request = viewerLinkRequest(target);
    const linkRequest = ++linkRequestRef.current;
    if (request.kind === "ignore") return;
    if (request.kind === "fragment") {
      const root = surfaceRef.current?.querySelector<HTMLElement>(".markdown-preview");
      if (root && !scrollToMarkdownFragment(root, request.fragment)) setStatusText(`This document has no section called #${request.fragment}.`);
      return;
    }
    try {
      // The link is resolved inside the folder that was opened; the target is read again, from scratch.
      const resolved = await api.resolveLink(place.root, tab.path, request.path);
      if (linkRequest !== linkRequestRef.current) return;
      if (resolved.kind === "folder") {
        const relative = resolved.relativePath ?? "";
        if (relative && !session?.expanded[listingKey(place.key, relative)]) viewer.expand(place.key, relative);
        setStatusText(`${viewerFileName(resolved.path)} is a folder. Its files are listed on the left.`);
        return;
      }
      // The document shown: its exact path, or another spelling of the same
      // file once the backend said which file each is.
      if (viewerLinkShowsDocument(resolved, tab)) {
        // Already shown: a link to it never opens a second tab.
        if (request.fragment === null) return;
        const root = surfaceRef.current?.querySelector<HTMLElement>(".markdown-preview");
        if (root && !scrollToMarkdownFragment(root, request.fragment)) setStatusText(`This document has no section called #${request.fragment}.`);
        return;
      }
      viewer.openFile(resolved.path, place.root, resolved.fragment ?? request.fragment);
    } catch (error) {
      if (linkRequest === linkRequestRef.current) setStatusText(viewerErrorText(error));
    }
  }, [api, place, session, setStatusText, tab, viewer]);

  const onSurfaceClick = useCallback((event: MouseEvent<HTMLElement>) => {
    const link = (event.target as HTMLElement).closest<HTMLElement>('[data-local-path], .markdown-preview a[href^="#"]');
    if (!link) return;
    event.preventDefault();
    const target = link.dataset.localPath ?? link.getAttribute("href");
    if (target != null) void followLink(target);
  }, [followLink]);

  const requestAdd = useCallback(() => {
    if (viewer.dirtyCount > 0) {
      setStatusText(VIEWER_ADD_BLOCKED_BY_DRAFTS);
      return;
    }
    setAddOpen(true);
  }, [setStatusText, viewer.dirtyCount]);

  const putBackInterrupted = useCallback(async () => {
    const interrupted = doc?.interruptedSave;
    if (!tab || !interrupted) return;
    if (viewerDraftDirty(draft)) {
      setStatusText(VIEWER_COPY.saveOrDiscardFirst);
      return;
    }
    // A draft kept for this file may be the only copy of what was typed: say
    // that it stays, and ask first (V1).
    const waitingEntry = storedDrafts[tab.key];
    const waitingDraft = waitingEntry === DRAFT_UNREADABLE ? null : waitingEntry;
    // The editor stays read-only from the question to the end, and what it
    // held when the put back began is remembered (runViewerPutBackFlow).
    const { key, name } = tab;
    const shownHash = doc?.contentHash;
    await runViewerPutBackFlow({
      hold: () => holdEditor(key),
      currentDraft: () => liveDraft(key),
      confirm: () => requestConfirm(VIEWER_COPY.interruptedPutBackQuestion(name, waitingDraft ? whenText(waitingDraft.savedAt) : null, Boolean(interrupted.olderLayout)), { confirmLabel: "Put back", cancelLabel: "Cancel" }),
      putBack: () => writingFile(async () => {
        const expected = interrupted.currentHash ?? shownHash ?? (await api.open(tab.path, "source", false)).contentHash;
        if (!expected) throw new Error("Not saved: Code Hangar couldn't read this file's current text. Nothing was changed.");
        // The text from before is an old copy (notas.old.md); a save by an
        // older Code Hangar kept it in its data folder instead.
        const result = interrupted.oldCopyDepth && interrupted.beforeHash
          ? await api.oldCopyRestore(tab.path, interrupted.oldCopyDepth, interrupted.beforeHash, expected, interrupted.oldCopyLocation ?? null)
          : interrupted.versionId != null
            ? await api.versionRestore(tab.path, String(interrupted.versionId), expected)
            : null;
        if (!result) throw new Error("Code Hangar has no copy of the text from before this save. Nothing was changed.");
        return result;
      }),
      settle: (outcome) => settlePutBack(key, name, outcome, "Put back the text from before the save that didn't finish.")
    });
  }, [api, doc, draft, holdEditor, liveDraft, requestConfirm, setStatusText, settlePutBack, storedDrafts, tab, writingFile]);

  const keepInterrupted = useCallback(async () => {
    if (!tab) return;
    try {
      await api.interruptedKeep(tab.path);
      dispatch({ type: "reload", key: tab.key });
      setStatusText(doc?.interruptedSave?.oldCopyPath
        ? `Kept the file as it is. The text from before stays ${doc.interruptedSave.oldCopyLocation === "nextToFile" ? "next to it" : "in Code Hangar's old copies folder"} as ${viewerFileName(doc.interruptedSave.oldCopyPath)}.`
        : "Kept the file as it is. The text from before is still in Previous versions.");
    } catch (error) {
      setStatusText(viewerErrorText(error));
    }
  }, [api, dispatch, doc, setStatusText, tab]);

  if (!session) return null;
  const title = tab?.name ?? (place ? viewerFileName(place.root) : "Viewer");
  const bannerText = tab?.projectRoot ? VIEWER_COPY.inProject(tab.name, viewerFileName(tab.projectRoot))
    : tab?.checkFailed && !tab.resolved ? VIEWER_COPY.checkFailed(tab.name)
    : tab && !tab.resolved
    ? (listUnavailable ? VIEWER_COPY.listUnavailable : VIEWER_COPY.checking(tab.name))
    : listUnavailable ? VIEWER_COPY.listUnavailable
    : place?.kind === "folder" ? VIEWER_COPY.folder(place.root)
    : tab ? VIEWER_COPY.file(tab.path) : place ? VIEWER_COPY.folder(place.root) : "";
  const addTarget = place?.kind === "folder" ? place.root : tab?.path ?? place?.root ?? null;
  const mode = tab?.mode ?? "rendered";
  const findEnabled = Boolean(preview?.state === "ready" && mode !== "edit");
  const otherNames = doc?.facts?.otherNames ?? 0;
  const savedAt = tab ? draftSavedAt[tab.key] : undefined;
  const interruptedOldCopy = doc?.interruptedSave?.oldCopyPath ? viewerFileName(doc.interruptedSave.oldCopyPath) : null;
  const interruptedLocation = doc?.interruptedSave?.oldCopyLocation ?? null;
  const shownOldCopyNote = tab && oldCopyNote?.key === tab.key ? oldCopyNote.text : null;
  const editNote = viewerEncodingEditNote(doc?.facts?.encoding ?? doc?.preview.textEncoding);

  return (
    <section className="viewer-surface" aria-label="Viewer" onKeyDown={onSurfaceKeyDown}>
      <header className="viewer-surface-banner" role="region" aria-label="Viewer">
        <div className="viewer-surface-heading">
          <div className="heading-with-help"><strong>Viewer: {title}</strong><ConceptHelp concept="viewer" /></div>
          <span role="status">{bannerText}</span>
        </div>
        <div className="viewer-surface-actions">
          {tab?.projectRoot && onOpenInProject ? (
            <button type="button" onClick={() => onOpenInProject(tab.path)} data-help={VIEWER_COPY.openInProjectHelp}>
              <FolderOpen size={15} /> Open in its project
            </button>
          ) : null}
          <button type="button" disabled={!allResolved || !addTarget} onClick={requestAdd} data-help={allResolved ? VIEWER_COPY.addHelp : VIEWER_COPY.addWaitHelp}>
            <FolderPlus size={15} /> Add its folder to my projects
          </button>
          <button type="button" onClick={onOpenAnotherFile} data-help={VIEWER_COPY.openAnotherHelp}>
            <FilePlus2 size={15} /> Open another file…
          </button>
          <button type="button" className="primary-button" onClick={onExit} data-help={VIEWER_COPY.exitHelp}>
            <LogOut size={15} /> Exit Viewer
          </button>
        </div>
      </header>

      <div className="viewer-surface-body">
        <aside className="viewer-surface-side">
          {session.places.length > 1 ? (
            <div className="viewer-place-switch" role="group" aria-label="Folders open in Viewer">
              {session.places.map((candidate) => (
                <button key={candidate.key} type="button" className={candidate.key === session.activePlaceKey ? "active" : ""} onClick={() => dispatch({ type: "activatePlace", key: candidate.key })} data-help={`Show the files in ${displayLocalPath(candidate.root)}.`}>
                  {viewerFileName(candidate.root)}
                </button>
              ))}
            </div>
          ) : null}
          {place ? <StandaloneFolderList place={place} listings={session.listings} expanded={session.expanded} activeKey={tab?.key ?? null} onOpen={openEntry} onExpand={expand} /> : null}
        </aside>

        <div className="viewer-surface-main">
          {session.tabs.length > 1 ? (
            <div className="viewer-tabs" role="tablist" aria-label="Files open in Viewer">
              {session.tabs.map((candidate) => (
                <span key={candidate.key} className={`viewer-tab${candidate.key === session.activeKey ? " active" : ""}`}>
                  <button type="button" role="tab" aria-selected={candidate.key === session.activeKey} onClick={() => dispatch({ type: "activate", key: candidate.key })} data-help={`Read ${candidate.name}.`}>
                    {candidate.name}{viewerDraftDirty(session.drafts[candidate.key]) ? " ●" : ""}
                  </button>
                  <button type="button" className="icon-button" aria-label={`Close ${candidate.name}`} onClick={() => void closeTab(candidate)} data-help={`Close ${candidate.name} in Viewer. The file stays as it is.`}><X size={13} /></button>
                </span>
              ))}
            </div>
          ) : null}

          {!tab ? (
            <p className="viewer-surface-empty muted">{VIEWER_COPY.nothingChosen}</p>
          ) : (
            <>
              <div className="viewer-surface-toolbar">
                <span className="viewer-surface-path" title={displayLocalPath(tab.path)}>{displayLocalPath(tab.path)}</span>
                <div className="viewer-mode-actions" role="group" aria-label="File view mode">
                  <button className={`segmented ${mode === "rendered" ? "active" : ""}`} type="button" onClick={() => void setMode("rendered")} data-help="Show this file formatted, the way it's meant to be read.">
                    <Eye size={15} /> Rendered
                  </button>
                  <button className={`segmented ${mode === "source" ? "active" : ""}`} type="button" onClick={() => void setMode("source")} data-help="Show this file's plain text, with line numbers.">
                    <TerminalSquare size={15} /> Source
                  </button>
                  <button
                    className={`segmented ${mode === "edit" ? "active" : ""}${editReason ? " locked" : ""}`}
                    type="button"
                    disabled={Boolean(editReason)}
                    aria-label={editReason ? "Edit text (not available)" : "Edit text"}
                    onClick={() => void setMode("edit")}
                    data-help={editReason ?? (editOn ? "Edit this file's text. Code Hangar saves your changes as a draft while you type; the file changes only when you review and save them." : "Turn on editing for this file. Code Hangar asks first, and each save keeps the text from before as an old copy.")}
                  >
                    <Pencil size={15} /> Edit text{viewerDraftDirty(draft) ? " ●" : ""}
                  </button>
                </div>
                {findEnabled ? <button className="toolbar-button" type="button" onClick={() => findRef.current?.open()} data-help="Find text in this file. Enter and Shift+Enter move between matches."><Search size={15} /> Find</button> : null}
                {mode === "edit" && draft && mutationAvailable ? (
                  <span className="viewer-draft-status">
                    {savedAt ? <span role="status">{VIEWER_COPY.draftSaved(shortTime(savedAt))}</span> : null}
                    <button className="toolbar-button" type="button" disabled={!viewerDraftDirty(draft) || saving} onClick={() => void saveDraftNow()} data-help={VIEWER_COPY.draftHelp}>
                      <NotebookPen size={15} /> Save draft
                    </button>
                  </span>
                ) : null}
              </div>

              {doc?.interruptedSave ? (
                <div className="viewer-surface-alert" role="alert">
                  <AlertTriangle size={16} />
                  <div>
                    <strong>{VIEWER_COPY.interruptedTitle}</strong>
                    <p>{VIEWER_COPY.interruptedBody(interruptedOldCopy, interruptedLocation)}</p>
                    {doc?.interruptedSave?.olderLayout ? <p>{VIEWER_COPY.interruptedOlderLayout}</p> : null}
                    <button type="button" className="primary-button" disabled={saving || !mutationAvailable} onClick={() => void putBackInterrupted()} data-help="Put the file back the way it was before that save. Code Hangar asks first. The text it has now is kept as a new old copy, and a draft of your changes is never deleted.">Put back the text from before</button>
                    <button type="button" disabled={saving || !mutationAvailable} onClick={() => void keepInterrupted()} data-help={interruptedOldCopy ? `Keep the file as it is now. The text from before stays ${interruptedLocation === "nextToFile" ? "next to it" : "in Code Hangar's old copies folder"} as ${interruptedOldCopy}.` : "Keep the file as it is now. The text from before stays in Previous versions."}>Keep the file as it is</button>
                  </div>
                </div>
              ) : null}
              {storedWaiting && stored && storedHeldBack && editReason === null ? (
                <div className="viewer-surface-alert viewer-draft-waiting" role="status">
                  <AlertTriangle size={16} />
                  <div>
                    <p>{VIEWER_COPY.draftOtherDrive(tab.name, whenText(stored.savedAt))}</p>
                    <button type="button" className="secondary-button" onClick={() => void continueOlderDraft()} data-help={VIEWER_COPY.draftOtherDriveContinueHelp}>Continue this draft anyway</button>
                    <button type="button" className="secondary-button" onClick={() => void deleteOlderDraft()} data-help="Delete that draft from Code Hangar's data folder. Code Hangar asks first. The file stays as it is.">Delete draft</button>
                  </div>
                </div>
              ) : null}
              {storedWaiting && stored && !storedHeldBack && mode !== "edit" && editReason === null ? (
                <div className="viewer-surface-alert viewer-draft-waiting" role="status">
                  <NotebookPen size={16} />
                  <div>
                    <p>{VIEWER_COPY.draftWaiting(tab.name, whenText(stored.savedAt))}</p>
                    <button type="button" className="primary-button" onClick={() => void setMode("edit")} data-help="Open Edit text with your draft, where you left it. Nothing is saved to the file until you review it.">Continue editing</button>
                    <button type="button" className="secondary-button" onClick={() => void deleteWaitingDraft()} data-help="Delete this draft from Code Hangar's data folder. Code Hangar asks first. The file stays as it is.">Delete draft</button>
                  </div>
                </div>
              ) : null}
              {draft?.afterPutBack && viewerDraftDirty(draft) ? (
                <div className="viewer-surface-alert viewer-kept-after-put-back" role="status">
                  <AlertTriangle size={16} />
                  <div>
                    {draft.putBackConflict ? (
                      <>
                        <p>{VIEWER_COPY.keptAfterPutBackConflict(tab.name, draft.putBackConflict)}</p>
                        <button type="button" className="primary-button" onClick={() => void copyKeptText()} data-help={VIEWER_COPY.keptAfterPutBackCopyHelp}>{VIEWER_COPY.keptAfterPutBackCopy}</button>
                      </>
                    ) : (
                      <>
                        <p>{VIEWER_COPY.keptAfterPutBack(tab.name)}</p>
                        <button type="button" className="primary-button" disabled={saving || editorHeld} onClick={() => void applyKeptOnRestored()} data-help={VIEWER_COPY.keptAfterPutBackApplyHelp}>{VIEWER_COPY.keptAfterPutBackApply}</button>
                      </>
                    )}
                    <button type="button" disabled={saving || editorHeld} onClick={() => void discardDraft()} data-help={VIEWER_COPY.keptAfterPutBackDiscardHelp}>Discard changes</button>
                  </div>
                </div>
              ) : null}
              {mode === "edit" && draft && stored && !storedWaiting && stored.baseHash !== draft.baselineHash && viewerDraftDirty(draft) && !draft.afterPutBack ? (
                <p className="viewer-surface-note" role="status"><AlertTriangle size={14} /> {VIEWER_COPY.draftStale}</p>
              ) : null}
              {mode === "edit" && editNote ? <p className="viewer-surface-note muted">{editNote}</p> : null}
              {otherNames > 0 ? <p className="viewer-surface-note"><Link2 size={14} /> {VIEWER_COPY.hardLink(otherNames)}</p> : null}
              {shownOldCopyNote ? (
                <div className="viewer-surface-note viewer-old-copy-note" role="status">
                  <FolderArchive size={14} />
                  <span>{shownOldCopyNote}</span>
                  <button type="button" className="toolbar-button" onClick={() => void openOldCopiesFolder(tab.path)} data-help={VIEWER_COPY.openOldCopiesFolderHelp}>{VIEWER_COPY.openOldCopiesFolder}</button>
                </div>
              ) : null}

              <article ref={surfaceRef} className="preview-surface viewer-surface-document" tabIndex={0} aria-label={`Document content: ${tab.name}`} onClick={onSurfaceClick}>
                <ReaderFind ref={findRef} surfaceRef={surfaceRef} enabled={findEnabled} contentRevision={preview} />
                {tab.error && !preview ? (
                  <div className="blocked-preview" role="alert">
                    <AlertTriangle size={28} />
                    <h2>Code Hangar can't show this file</h2>
                    <p>{tab.error}</p>
                    <button type="button" onClick={() => dispatch({ type: "reload", key: tab.key })} data-help="Read this file again. Nothing is changed.">Try again</button>
                  </div>
                ) : !preview ? (
                  <p className="muted viewer-surface-loading"><RefreshCcw className="spin" size={14} /> Reading {tab.name}…</p>
                ) : (
                  <PreviewPane
                    preview={preview}
                    onReveal={() => undefined}
                    canReveal={false}
                    onOpenProtectedSettings={() => undefined}
                    outsideProjects
                    editing={mode === "edit" && editReason === null && draft !== undefined}
                    editor={editor}
                  />
                )}
                {tab.error && preview ? <p className="viewer-surface-note" role="status">{tab.error}</p> : null}
              </article>

              <p className="viewer-surface-note muted"><MessageSquareOff size={14} /> {VIEWER_COPY.comments}</p>
              {mutationAvailable && doc ? (
                <StandalonePreviousVersions
                  key={tab.key}
                  path={tab.path}
                  name={tab.name}
                  revision={versionsRevision}
                  expectedHash={doc.contentHash ?? null}
                  canPutBack={editOn && editReason === null && !viewerDraftDirty(draft) && !saving}
                  putBackBlockedReason={editReason ?? (viewerDraftDirty(draft) ? "Save or discard your changes first." : "Turn on editing for this file to put a copy back.")}
                  requestConfirm={requestConfirm}
                  onPutBackStart={() => {
                    // Read-only from the question to the end; remember what the editor held.
                    putBackStartRef.current[tab.key] = liveDraft(tab.key)?.text;
                    return holdEditor(tab.key);
                  }}
                  onRestored={(result) => {
                    if (keptTypingAfterPutBack(tab.key, tab.name, putBackStartRef.current[tab.key], result.afterHash)) return;
                    dispatch({ type: "restored", key: tab.key });
                    keepDraftAfterPutBack(tab.key);
                  }}
                  setStatusText={setStatusText}
                  api={api}
                />
              ) : null}
            </>
          )}
        </div>
      </div>
      {addOpen && addTarget ? (
        <StandaloneAddToProjectsDialog
          path={addTarget}
          api={api}
          onCancel={() => setAddOpen(false)}
          onAdd={(folder) => {
            setAddOpen(false);
            onAddFolderToProjects(folder);
          }}
        />
      ) : null}
    </section>
  );
}
