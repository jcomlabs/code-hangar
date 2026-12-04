import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState, type MutableRefObject } from "react";
import { hasTauriRuntime } from "./api";
import { pendingFileWrites, setEditCloseReady, setEditClosing } from "./editLifecycle";
import { viewerDraftDirty, viewerDraftUnkept, type ViewerSession } from "./standalone/standaloneSession";
import type { ReviewDeleteMode } from "./types";

interface NativeCloseRequest {
  requestId: number;
  quit: boolean;
  /** Set by the backend when one of its own Windows questions is open right now. */
  nativeQuestionOpen?: boolean;
}

/** Something Code Hangar is doing right now that closing would cut short, named for the person. */
export interface CloseBlocker {
  label: string;
  startedAt?: number;
  /**
   * The work has asked its Windows question (a backup, move or restore asks
   * one before it starts) and nothing has started yet: the answer is in a
   * Windows window, not in Code Hangar.
   */
  awaitingWindows?: boolean;
  /** Which kind of work it is, so the running-tasks panel offers that work's own Stop. */
  task?: "backup" | "move" | "restore" | "restoreAll" | "finalRemove" | "delete";
  /** For a delete from Review & clean: the way to delete chosen, so its Stop says what stopping does. */
  deleteMode?: ReviewDeleteMode;
}

/** After this long, a blocked close offers Close anyway even on the first try. */
export const CLOSE_ANYWAY_AFTER_MS = 30_000;

/** What closing says while a Windows question is open. It offers nothing else: the answer is there. */
export const WINDOWS_QUESTION_CLOSE_MESSAGE = "Code Hangar is waiting for your answer in a Windows window. Answer it there, then close.";

/** How often a "Code Hangar is still: …" status counts on while it is shown. */
const BLOCKED_STATUS_TICK_MS = 1_000;

function lowerFirst(text: string) {
  return text.length > 0 ? text[0].toLowerCase() + text.slice(1) : text;
}
function elapsed(ms: number) {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.floor(seconds / 60);
  return seconds % 60 === 0 || minutes >= 10 ? `${minutes} min` : `${minutes} min ${seconds % 60} s`;
}
function clockTime(ms: number) {
  return new Date(ms).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

/** "a.md", "a.md and b.md", "a.md, b.md and c.md", "a.md, b.md, c.md and 2 more". */
export function namedFileList(names: readonly string[], max = 3) {
  const unique = [...new Set(names.filter(Boolean))];
  if (unique.length === 0) return "";
  if (unique.length > max) return `${unique.slice(0, max).join(", ")} and ${unique.length - max} more`;
  if (unique.length === 1) return unique[0];
  return `${unique.slice(0, -1).join(", ")} and ${unique[unique.length - 1]}`;
}

/** How many files a move covers, as its confirmation counts them; null when the check didn't count them. */
export function moveScopeFileCount(
  scope: { fileCount: number; protectedFileCount: number } | null | undefined,
  includeProtected: boolean
) {
  return scope ? scope.fileCount + (includeProtected ? scope.protectedFileCount : 0) : null;
}

/** "Moving the folder movebatch (40 files) to Recovery": what a running move is, for the close guard. */
export function moveActivityLabel(target: { kind: string; displayName: string }, fileCount: number | null | undefined) {
  const files = fileCount != null && fileCount > 0 ? ` (${fileCount.toLocaleString("en-GB")} ${fileCount === 1 ? "file" : "files"})` : "";
  if (target.kind === "file") return `Moving ${target.displayName} to Recovery`;
  const what = target.kind === "project" ? "the project" : "the folder";
  return `Moving ${what} ${target.displayName}${files} to Recovery`;
}

/** "saving notes.md (12 s); moving 3 items to Recovery" - every item, with how long it has run when known. */
export function describeCloseBlockers(blockers: readonly CloseBlocker[], now: number) {
  return blockers
    .map((blocker) => `${lowerFirst(blocker.label)}${blocker.startedAt != null ? ` (${elapsed(now - blocker.startedAt)})` : ""}`)
    .join("; ");
}

/** The same items with the clock time each started: true however long a dialog stays open. */
function describeCloseBlockersSince(blockers: readonly CloseBlocker[]) {
  return blockers
    .map((blocker) => `${lowerFirst(blocker.label)}${blocker.startedAt != null ? ` (started ${clockTime(blocker.startedAt)})` : ""}`)
    .join("; ");
}

export function closeBlockedMessage(blockers: readonly CloseBlocker[], now: number) {
  const one = blockers.length === 1;
  return `Code Hangar is still: ${describeCloseBlockers(blockers, now)}. Wait for ${one ? "it" : "these"} to finish, then close. If ${one ? "it seems" : "they seem"} stuck, close again to choose Close anyway. The running tasks button at the top of the window shows ${one ? "it" : "each one"} and stops what is safe to stop.`;
}

/** " in notes.md" / " in a.md, b.md, c.md and 2 more", or nothing when no file is named. */
function inFiles(names: readonly string[] | undefined) {
  const list = namedFileList(names ?? []);
  return list ? ` in ${list}` : "";
}

/** Drafts the Viewer already kept: closing doesn't lose them, and the question says so. */
function keptDraftsNote(kept: readonly string[] | undefined) {
  const unique = [...new Set((kept ?? []).filter(Boolean))];
  if (unique.length === 0) return "";
  const one = unique.length === 1;
  return ` Your Viewer draft${one ? "" : "s"} of ${namedFileList(unique)} ${one ? "is" : "are"} already kept in Code Hangar and ${one ? "comes" : "come"} back when you open ${one ? "it" : "them"} in the Viewer again.`;
}

export function closeAnywayMessage(blockers: readonly CloseBlocker[], _now: number, draftCount: number, draftNames?: readonly string[]) {
  const one = blockers.length === 1;
  const drafts = draftCount > 0
    ? ` Your ${draftCount} unsaved change${draftCount === 1 ? "" : "s"}${inFiles(draftNames)} ${draftCount === 1 ? "is" : "are"} thrown away too.`
    : "";
  return `Code Hangar is still: ${describeCloseBlockersSince(blockers)}.\n\nIf you close now, ${one ? "this is" : "these are"} interrupted.${drafts} Code Hangar checks and recovers interrupted work the next time it starts.`;
}

/** The question before closing throws unsaved changes away, naming the files (up to 3, then "and N more"). */
export function unsavedChangesCloseMessage(draftCount: number, quit: boolean, draftNames?: readonly string[], keptNames?: readonly string[]) {
  const one = draftCount === 1;
  return `You have ${draftCount} unsaved change${one ? "" : "s"}${inFiles(draftNames)}. If you close now, ${one ? "it's" : "they're"} thrown away ${quit ? "when Code Hangar exits" : "when this window closes"}. Your files stay as they are.${keptDraftsNote(keptNames)}`;
}

/**
 * The Viewer's unsaved files for the close question: those closing would lose
 * (`unkept`) and those already kept as a draft in Code Hangar (`kept`), by file
 * name. Counted the same way as viewerUnkeptCount, so the number and the names agree.
 */
export function viewerCloseDraftNames(session: Pick<ViewerSession, "tabs" | "drafts"> | null | undefined) {
  const unkept: string[] = [];
  const kept: string[] = [];
  if (!session) return { unkept, kept };
  for (const [key, draft] of Object.entries(session.drafts)) {
    if (!viewerDraftDirty(draft)) continue;
    const tab = session.tabs.find((candidate) => candidate.key === key);
    const name = tab?.name || tab?.path.split(/[\\/]/).filter(Boolean).pop() || key.split(/[\\/]/).filter(Boolean).pop() || key;
    (viewerDraftUnkept(draft) ? unkept : kept).push(name);
  }
  return { unkept, kept };
}

/** The first line of a question's text, short enough for the status bar. */
export function questionTitle(message: string, max = 140) {
  const first = message.split(/\n/).map((line) => line.trim()).find(Boolean) ?? "";
  if (!first) return "an open question";
  return first.length > max ? `${first.slice(0, max - 1).trimEnd()}…` : first;
}

export function questionWaitingMessage(question: string, blockers: readonly CloseBlocker[], now: number) {
  const ended = /[.?!…]$/.test(question) ? question : `${question}.`;
  const also = blockers.length > 0 ? ` Code Hangar is also still: ${describeCloseBlockers(blockers, now)}.` : "";
  return `A question is waiting for your answer: ${ended} Answer it, then close.${also}`;
}

/** Moves focus into the open question dialog (the top-most one), so it is the first thing seen. */
export function focusOpenQuestion() {
  if (typeof document === "undefined") return;
  const dialogs = document.querySelectorAll<HTMLElement>('[role="dialog"][aria-modal="true"], [role="alertdialog"]');
  const dialog = dialogs[dialogs.length - 1];
  if (!dialog) return;
  dialog.scrollIntoView?.({ block: "nearest" });
  // The dialog itself, never a button: Enter must not answer the question by accident.
  if (!dialog.hasAttribute("tabindex")) dialog.setAttribute("tabindex", "-1");
  dialog.focus();
}

/** The same set of pending items, whatever order they were reported in. */
function blockerKey(blockers: readonly CloseBlocker[]) {
  return blockers.map((blocker) => `${blocker.label}\u0000${blocker.startedAt ?? ""}`).sort().join("\n");
}

export function useNativeCloseGuard({ draftCount, draftNames, keptDraftNames, activities, question, onQuestionWaiting, confirmDiscard, confirmCloseAnyway, onStatus, currentStatus, pendingRef }: {
  draftCount: number;
  /** The files whose unsaved changes closing throws away, by name (one per file). */
  draftNames?: readonly string[];
  /** Viewer files whose changes are already kept as a draft: closing doesn't lose them. */
  keptDraftNames?: readonly string[];
  /** Operations running now (a move, a backup, a restore, a permanent delete), each named. File writes are read from editLifecycle. */
  activities: readonly CloseBlocker[];
  /** The title of a question dialog waiting for an answer, or null. */
  question: string | null;
  /** Brings the waiting question to the person's attention. */
  onQuestionWaiting?: () => void;
  confirmDiscard: (message: string) => Promise<boolean>;
  /** Asks whether to close although the named work is interrupted (danger). */
  confirmCloseAnyway: (message: string) => Promise<boolean>;
  onStatus: (message: string) => void;
  /** The status line on screen now. While it still shows a "Code Hangar is still: …" message, that message counts on each second. */
  currentStatus?: string;
  pendingRef: MutableRefObject<boolean>;
}) {
  const [ready, setReady] = useState(() => !hasTauriRuntime());
  const [pending, setPending] = useState(false);
  const latest = useRef({ draftCount, draftNames, keptDraftNames, activities, question, onQuestionWaiting, confirmDiscard, confirmCloseAnyway, onStatus, currentStatus });
  latest.current = { draftCount, draftNames, keptDraftNames, activities, question, onQuestionWaiting, confirmDiscard, confirmCloseAnyway, onStatus, currentStatus };

  useEffect(() => {
    setEditCloseReady(false);
    if (!hasTauriRuntime()) {
      setEditCloseReady(true);
      return () => setEditCloseReady(false);
    }
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    let activeRequestId: number | null = null;
    // What the last blocked close attempt was waiting for. The same items on the
    // next attempt mean the person has waited and still wants to close: they're
    // offered Close anyway instead of being turned away again.
    let lastBlockedKey: string | null = null;
    // A "Code Hangar is still: moving … (13 s)" status counts on while it is
    // the status shown and the same work is still running; it stops as soon as
    // anything else is shown or the work changes.
    let tick: ReturnType<typeof setInterval> | null = null;
    const stopTicking = () => {
      if (tick !== null) clearInterval(tick);
      tick = null;
    };
    const showCounting = (key: string, build: (blockers: CloseBlocker[], now: number) => string) => {
      stopTicking();
      let shown = build([...pendingFileWrites(), ...latest.current.activities], Date.now());
      latest.current.onStatus(shown);
      tick = setInterval(() => {
        const current = latest.current;
        const blockers: CloseBlocker[] = [...pendingFileWrites(), ...current.activities];
        // Only while this message is still the one on screen, for the same work.
        if (cancelled || current.currentStatus !== shown || blockers.length === 0 || blockerKey(blockers) !== key) {
          stopTicking();
          return;
        }
        shown = build(blockers, Date.now());
        current.onStatus(shown);
      }, BLOCKED_STATUS_TICK_MS);
    };
    void listen<NativeCloseRequest>("resident-close-requested", ({ payload }) => {
      if (cancelled) return;
      if (pendingRef.current) {
        if (activeRequestId !== payload.requestId) {
          // Rust can consume the previous reply before its invoke promise has
          // settled here. Do not lose a new ID in that gap and strand `pending`.
          // A duplicate of the active question already has a response in flight.
          void invoke("resident_close_respond", { requestId: payload.requestId, allow: false }).catch((error) => {
            latest.current.onStatus(`Code Hangar couldn't answer a second request to close. Try closing again: ${error instanceof Error ? error.message : String(error)}`);
          });
        }
        return;
      }
      activeRequestId = payload.requestId;
      pendingRef.current = true;
      setEditClosing(true);
      setPending(true);
      stopTicking();
      void (async () => {
        let allow = false;
        try {
          const current = latest.current;
          const now = Date.now();
          const blockers: CloseBlocker[] = [...pendingFileWrites(), ...current.activities];
          if (payload.nativeQuestionOpen === true || blockers.some((blocker) => blocker.awaitingWindows)) {
            // A Windows question is open (and sits on top of this window). Its
            // answer is there; nothing is asked here, so no in-app question
            // ends up under it.
            current.onStatus(WINDOWS_QUESTION_CLOSE_MESSAGE);
          } else if (current.question) {
            // An open question is answered (or cancelled) by the person, so it
            // never traps them: name it and bring it forward.
            const question = current.question;
            if (blockers.some((blocker) => blocker.startedAt != null)) {
              showCounting(blockerKey(blockers), (running, at) => questionWaitingMessage(question, running, at));
            } else {
              current.onStatus(questionWaitingMessage(question, blockers, now));
            }
            current.onQuestionWaiting?.();
          } else if (blockers.length > 0) {
            const key = blockerKey(blockers);
            const longRunning = blockers.some((blocker) => blocker.startedAt != null && now - blocker.startedAt >= CLOSE_ANYWAY_AFTER_MS);
            if (key === lastBlockedKey || longRunning) {
              allow = await current.confirmCloseAnyway(closeAnywayMessage(blockers, now, current.draftCount, current.draftNames));
              if (!allow) showCounting(key, closeBlockedMessage);
            } else {
              showCounting(key, closeBlockedMessage);
            }
            lastBlockedKey = allow ? null : key;
          } else {
            lastBlockedKey = null;
            allow = current.draftCount === 0 || await current.confirmDiscard(
              unsavedChangesCloseMessage(current.draftCount, payload.quit, current.draftNames, current.keptDraftNames)
            );
          }
          await invoke("resident_close_respond", { requestId: payload.requestId, allow });
        } catch (error) {
          latest.current.onStatus(`The window stayed open because Code Hangar couldn't confirm closing: ${error instanceof Error ? error.message : String(error)}`);
          // Release an unresolved handshake after any frontend failure. A reply
          // already consumed by Rust is harmlessly rejected as stale.
          await invoke("resident_close_respond", { requestId: payload.requestId, allow: false }).catch(() => undefined);
        } finally {
          activeRequestId = null;
          pendingRef.current = false;
          setEditClosing(false);
          if (!cancelled) setPending(false);
        }
      })();
    }).then(async (stop) => {
      if (cancelled) { stop(); return; }
      unlisten = stop;
      await invoke("resident_close_ready");
      if (!cancelled) {
        setEditCloseReady(true);
        setReady(true);
      }
    }).catch((error) => {
      latest.current.onStatus(`Editing stays off until Code Hangar can warn you about unsaved changes on close: ${error instanceof Error ? error.message : String(error)}`);
    });
    return () => { cancelled = true; stopTicking(); setEditCloseReady(false); unlisten?.(); };
  }, [pendingRef]);

  return { ready, pending, pendingRef };
}
