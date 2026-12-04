import { Info } from "lucide-react";

import type { ShrinkSuggestion } from "./types";

/**
 * Owner decision 15b: Code Hangar suggests shrinking its own data file when a lot
 * of it is unused, and never shrinks on its own. The backend decides whether there
 * is a suggestion (`hangar_api::data_file_shrink_suggestion`: at least 500 MB and a
 * quarter of the file unused, and after "Not now" only once another 500 MB is
 * unused). This module says it and wires its two buttons:
 *
 * - "Shrink at next start" saves the same at-next-start request as Settings ›
 *   Shrink Code Hangar's data file (`api.compactDatabase`). It doesn't restart:
 *   the shrink happens whenever Code Hangar next starts, which is after Exit Code
 *   Hangar in the tray or a Windows restart (closing the window keeps it running).
 * - "Not now" saves the unused space it saw (`api.dataFileShrinkSuggestionDismiss`).
 *
 * Once asked, the waiting shrink stays visible and can be taken back: Settings ›
 * Project folders shows "Shrinks the next time Code Hangar starts" with "Don't shrink"
 * (`PendingShrinkLine`, `api.dataFileShrinkPending` / `api.dataFileShrinkWithdraw`).
 */

/** After the list is open, wait this long before asking: startup work comes first. */
export const SHRINK_SUGGESTION_DELAY_MS = 4000;

const MB = 1_048_576;
const GB = 1024 * MB;

/** "1.8 GB" or "640 MB": the rounded size the suggestion names after "about". */
export function aboutDataSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 MB";
  const megabytes = Math.round(bytes / MB);
  if (megabytes >= 1024) return `${(bytes / GB).toFixed(1)} GB`;
  return `${Math.max(1, megabytes)} MB`;
}

export function shrinkSuggestionTitle(suggestion: ShrinkSuggestion): string {
  return `Code Hangar's data file has about ${aboutDataSize(suggestion.unusedBytes)} it no longer uses.`;
}

export const SHRINK_SUGGESTION_QUESTION = "Shrink it the next time Code Hangar starts?";
export const SHRINK_SUGGESTION_ACCEPT_LABEL = "Shrink at next start";
export const SHRINK_SUGGESTION_DISMISS_LABEL = "Not now";
/**
 * Closing the window keeps Code Hangar running in the tray (resident.rs `finish_close`
 * with quit false), so "next start" only comes after Exit Code Hangar or a Windows
 * restart. Both lines say so.
 */
export const SHRINK_WHEN_NEXT_START =
  "after you choose Exit Code Hangar in the tray, or restart Windows";
export const SHRINK_SUGGESTION_REQUESTED =
  `Code Hangar shrinks its data file the next time it starts: ${SHRINK_WHEN_NEXT_START}. Nothing is removed, and your project files don't change.`;
export const SHRINK_SUGGESTION_ACCEPT_HELP =
  `Code Hangar shrinks the file before it opens next time: ${SHRINK_WHEN_NEXT_START}. With many projects that start can take several minutes. Nothing is removed, and your project files don't change. To do it now, use Settings › Shrink Code Hangar's data file.`;

/** Settings' line while a shrink waits for the next start. */
export const SHRINK_PENDING_LINE =
  `Shrinks the next time Code Hangar starts: ${SHRINK_WHEN_NEXT_START}.`;
export const SHRINK_PENDING_WITHDRAW_LABEL = "Don't shrink";
export const SHRINK_PENDING_WITHDRAW_HELP =
  "Takes back the request. Code Hangar's data file stays as it is, and you can shrink it any time here.";
export const SHRINK_PENDING_WITHDRAWN =
  "Code Hangar won't shrink its data file at the next start. Nothing changed.";
/** Sent when a shrink is asked for or taken back, so an open Settings page shows it. */
export const SHRINK_PENDING_CHANGED_EVENT = "codehangar:shrink-pending-changed";

/** Tell an open Settings page that the waiting shrink changed. */
export function announceShrinkPendingChanged() {
  if (typeof window !== "undefined" && typeof window.dispatchEvent === "function") {
    window.dispatchEvent(new Event(SHRINK_PENDING_CHANGED_EVENT));
  }
}

/** The waiting shrink in Settings, with "Don't shrink". No hooks, so a test can call it. */
export function PendingShrinkLine({ busy, onWithdraw }: { busy: boolean; onWithdraw: () => void }) {
  return (
    <div className="shrink-pending-line">
      <small>{SHRINK_PENDING_LINE}</small>
      <button
        type="button"
        className="secondary-button compact"
        disabled={busy}
        data-help={SHRINK_PENDING_WITHDRAW_HELP}
        onClick={onWithdraw}
      >
        {busy ? "Saving…" : SHRINK_PENDING_WITHDRAW_LABEL}
      </button>
    </div>
  );
}

export interface ShrinkSuggestionDeps {
  /** The existing at-next-start request (`api.compactDatabase`). */
  requestShrinkAtNextStart: () => Promise<void>;
  /** Remember "Not now" (`api.dataFileShrinkSuggestionDismiss`). */
  dismiss: () => Promise<void>;
  /** Close the card. */
  close: () => void;
  setBusy: (busy: boolean) => void;
  setStatusText: (text: string) => void;
  /** A plain line for a failed step, e.g. `backendErrorLine`. */
  errorLine: (error: unknown, action: string) => string;
}

export function shrinkSuggestionActions(deps: ShrinkSuggestionDeps) {
  return {
    /** Saves the request only. A refusal (a scan running) leaves the card open to try again. */
    async shrink(): Promise<void> {
      deps.setBusy(true);
      try {
        await deps.requestShrinkAtNextStart();
        deps.close();
        deps.setStatusText(SHRINK_SUGGESTION_REQUESTED);
        announceShrinkPendingChanged();
      } catch (error) {
        deps.setStatusText(deps.errorLine(error, "shrink Code Hangar's data file"));
      } finally {
        deps.setBusy(false);
      }
    },
    /** Closes at once; the answer is saved behind it. */
    async notNow(): Promise<void> {
      deps.close();
      try {
        await deps.dismiss();
      } catch (error) {
        deps.setStatusText(deps.errorLine(error, "save your answer"));
      }
    }
  };
}

/** The suggestion card. No hooks, so a test can call it and press its buttons. */
export function ShrinkSuggestionCard({
  suggestion,
  busy,
  onShrink,
  onNotNow
}: {
  suggestion: ShrinkSuggestion;
  busy: boolean;
  onShrink: () => void;
  onNotNow: () => void;
}) {
  const title = shrinkSuggestionTitle(suggestion);
  return (
    // No role of its own: the moment stack it sits in is already the polite live region.
    <div className="moment-card shrink-suggestion-card" data-tone="info">
      <span className="moment-mark" aria-hidden="true">
        <Info size={15} aria-hidden="true" />
      </span>
      <div className="moment-body">
        <strong className="moment-title">{title}</strong>
        <span className="moment-detail">{SHRINK_SUGGESTION_QUESTION}</span>
        <div className="shrink-suggestion-actions">
          <button
            type="button"
            className="secondary-button compact"
            disabled={busy}
            data-help={SHRINK_SUGGESTION_ACCEPT_HELP}
            onClick={onShrink}
          >
            {busy ? "Saving…" : SHRINK_SUGGESTION_ACCEPT_LABEL}
          </button>
          <button
            type="button"
            className="secondary-button compact"
            disabled={busy}
            data-help="Code Hangar asks again only after another 500 MB of its data file is unused. You can shrink it any time in Settings."
            onClick={onNotNow}
          >
            {SHRINK_SUGGESTION_DISMISS_LABEL}
          </button>
        </div>
      </div>
    </div>
  );
}
