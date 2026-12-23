import type { StartOverCancelResult } from "./types";

export function unregisterRootConfirmationMessage(path: string | null | undefined): string {
  const target = path?.trim() || "this project folder";
  return `Remove ${target} from Code Hangar?\n\nThe folder and its files stay on your PC. Code Hangar forgets what it read there. You can add the folder again later.`;
}

export function unregisterProjectConfirmationMessage(name: string): string {
  const target = name.trim() || "this project";
  return `Remove ${target} from Code Hangar?\n\nIts folder and files stay on your PC. Code Hangar forgets what it read there. You can add the project again later.`;
}

/**
 * "Start over" restarts the app, so the next step (add projects again) has to
 * be offered by the NEXT launch. The choice is remembered in browser storage,
 * which the restart does not erase, and taken exactly once.
 */
export const START_OVER_NOTICE_STORAGE_KEY = "codehangar:start-over-notice-v1";

export type StartOverNotice = "kept-recovery" | "erased-recovery";

function defaultStorage(): Storage | null {
  try {
    return typeof window !== "undefined" ? window.localStorage : null;
  } catch {
    return null;
  }
}

export function rememberStartOverNotice(notice: StartOverNotice, storage: Storage | null = defaultStorage()): void {
  try {
    storage?.setItem(START_OVER_NOTICE_STORAGE_KEY, notice);
  } catch {
    // Storage can be unavailable; the restart still happens, only the hint is lost.
  }
}

export function takeStartOverNotice(storage: Storage | null = defaultStorage()): StartOverNotice | null {
  try {
    const value = storage?.getItem(START_OVER_NOTICE_STORAGE_KEY) ?? null;
    if (value !== null) storage?.removeItem(START_OVER_NOTICE_STORAGE_KEY);
    return value === "kept-recovery" || value === "erased-recovery" ? value : null;
  } catch {
    return null;
  }
}

/** The backend's one-time startup message (hangar_core::StartupNotice). */
export interface StartOverStartupNotice {
  code: string;
  tone: string;
  title: string;
  detail: string;
  technical?: string | null;
}

export type StartOverNextStep = "add-projects" | "recovery" | "project-folders" | null;

export interface StartOverMoment {
  tone: "success" | "attention";
  title: string;
  detail: string;
  next: StartOverNextStep;
}

/**
 * The moment shown on the first launch after "Start over". The backend's
 * notice reports what really happened at this launch (erased, Recovery kept,
 * Recovery not back yet, not applied). A remembered choice can only identify the request.
 */
export function startOverMoment(
  backend: StartOverStartupNotice | null | undefined,
  remembered: StartOverNotice | null
): StartOverMoment | null {
  if (backend && backend.code.startsWith("start_over_")) {
    const next: StartOverNextStep = backend.code === "start_over_done" || backend.code === "start_over_recovery_kept"
      ? "add-projects"
      : backend.code === "start_over_recovery_restored" || backend.code === "start_over_recovery_not_restored"
        ? "recovery"
        // Not done yet, or still waiting: Project folders offers Start over
        // again, and "Cancel start over" while a request waits.
        : backend.code === "start_over_not_done" || backend.code === "start_over_waiting"
          ? "project-folders"
          : null;
    return {
      tone: backend.tone === "attention" ? "attention" : "success",
      title: backend.title,
      detail: backend.detail,
      next
    };
  }
  if (!remembered) return null;
  return { tone: "attention", ...startOverNoticeCopy(remembered, backend === undefined), next: "project-folders" };
}

/** The start-over line the Add projects welcome opens with. */
export interface StartOverWelcome {
  title: string;
  detail: string;
}

/**
 * A start over that worked and leads to Add projects is said inside the Add
 * projects welcome, so the person sees one window, not a notice on top of the
 * welcome. Anything that needs attention (not done yet, still waiting, Recovery
 * not back) is never folded: it stays its own notice with its own next step.
 */
export function startOverWelcome(moment: StartOverMoment | null): StartOverWelcome | null {
  if (!moment || moment.tone !== "success" || moment.next !== "add-projects") return null;
  return { title: moment.title, detail: moment.detail };
}

export type StartOverWelcomeStep = "wait" | "open" | "shown" | "clear";

/**
 * What to do with a pending start-over welcome, whichever arrives first: the
 * startup's own Add projects dialog or the backend's notice. "open" opens Add
 * projects once startup has settled and no tour covers the screen; "shown"
 * records that the welcome is on screen; "clear" drops it once that dialog has
 * closed, so it is said exactly once.
 */
export function startOverWelcomeStep(state: {
  pending: boolean;
  dialogVisible: boolean;
  shown: boolean;
  startupResolved: boolean;
  tourActive: boolean;
}): StartOverWelcomeStep {
  if (!state.pending) return "wait";
  if (state.dialogVisible) return state.shown ? "wait" : "shown";
  if (state.shown) return "clear";
  return state.startupResolved && !state.tourActive ? "open" : "wait";
}

/** Keep the original request identifiable when this launch has no confirmed outcome. */
export function startOverNoticeCopy(notice: StartOverNotice, unavailable = false): { title: string; detail: string } {
  const choice = notice === "kept-recovery" ? "You asked to keep Recovery." : "You asked to erase Recovery.";
  const result = unavailable ? "Code Hangar couldn't read the startup result." : "There is no startup result for that request.";
  return { title: "Start over is unconfirmed", detail: `${choice} ${result} Open Project folders to check whether a restart is still waiting.` };
}

/** What cancelling a waiting start over says, from Settings or from the running-tasks panel. */
export function startOverCancelMessage(result: StartOverCancelResult): string {
  return result.cancelled
    ? "Start over cancelled. Nothing was erased, and your projects, settings and Recovery stay as they are."
    : "No start over was waiting, so nothing changed.";
}
