import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import { startOverCancelMessage, takeStartOverNotice } from "../settingsActions";
import type { StartOverStatus } from "../types";

/**
 * A start over the last launch couldn't finish: Code Hangar deletes its data
 * file when it starts, and Windows refuses while another program still has the
 * file open. Until then the request waits (file actions are paused), so this
 * card offers the two ways forward: restart once the other program is closed,
 * or cancel the start over. Cancelling withdraws the request and the copy of
 * Recovery saved for it; the data file, and everything in it, stays as it is.
 */
export const START_OVER_WAITING_TITLE = "Start over is waiting";
export const START_OVER_WAITING_DETAIL = "Code Hangar erases its list the next time it starts. If that didn't happen, another program may still have Code Hangar's data file open. Close it, then restart Code Hangar.";
export const START_OVER_CANCEL_HELP = "Withdraws the start over. Nothing is erased: your projects, settings and Recovery stay as they are.";
export const START_OVER_RESTART_HELP = "Restarts Code Hangar so it can finish starting over. Close any other program using Code Hangar's data file first.";

export function startOverWaitingChoice(keepRecovery: boolean | null): string | null {
  if (keepRecovery === true) return "You chose Keep Recovery.";
  if (keepRecovery === false) return "You chose Erase Recovery too.";
  return null;
}

export { startOverCancelMessage };

export function StartOverWaitingNotice({
  keepRecovery,
  busy,
  onCancel,
  onRestart
}: {
  keepRecovery: boolean | null;
  busy: "cancel" | "restart" | null;
  onCancel: () => void;
  onRestart: () => void;
}) {
  const choice = startOverWaitingChoice(keepRecovery);
  return (
    <div className="start-over-waiting" role="status" data-help="A start over you asked for hasn't finished yet. Restart Code Hangar to finish it, or cancel it here.">
      <strong>{START_OVER_WAITING_TITLE}</strong>
      <p>{START_OVER_WAITING_DETAIL}{choice ? ` ${choice}` : ""}</p>
      <div className="start-over-waiting-actions">
        <button type="button" className="secondary-button" disabled={busy !== null} onClick={onRestart} data-help={START_OVER_RESTART_HELP}>
          {busy === "restart" ? "Restarting…" : "Restart Code Hangar"}
        </button>
        <button type="button" className="secondary-button" disabled={busy !== null} onClick={onCancel} data-help={START_OVER_CANCEL_HELP}>
          {busy === "cancel" ? "Cancelling…" : "Cancel start over"}
        </button>
      </div>
    </div>
  );
}

const STATUS_RECHECK_MS = 15_000;

/** Settings › Project folders: shown only while a start over is waiting. */
export function StartOverWaitingCard({ onCancelled }: { onCancelled?: (message: string) => void }) {
  const [status, setStatus] = useState<StartOverStatus | null>(null);
  const [busy, setBusy] = useState<"cancel" | "restart" | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const mounted = useRef(true);

  const refresh = useCallback(() => {
    void api.startOverStatus().then(
      (next) => {
        if (mounted.current) setStatus(next);
      },
      () => undefined
    );
  }, []);

  useEffect(() => {
    mounted.current = true;
    refresh();
    // A restart that fails leaves the request waiting in this same window, so
    // look again now and then, and whenever the window comes back to the front.
    const timer = window.setInterval(refresh, STATUS_RECHECK_MS);
    window.addEventListener("focus", refresh);
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [refresh]);

  const cancel = async () => {
    setBusy("cancel");
    setMessage(null);
    try {
      const result = await api.cancelStartOver();
      if (!mounted.current) return;
      const done = startOverCancelMessage(result);
      // Start over remembered its choice for the next launch before it tried
      // to restart. Nothing was erased, so that launch must not say otherwise.
      if (result.cancelled) takeStartOverNotice();
      setMessage(done);
      setStatus({ waiting: false, keepRecovery: null });
      onCancelled?.(done);
    } catch (error) {
      if (!mounted.current) return;
      // The backend says why and that nothing changed.
      setMessage(error instanceof Error ? error.message : String(error));
      refresh();
    } finally {
      if (mounted.current) setBusy(null);
    }
  };

  const restart = async () => {
    setBusy("restart");
    setMessage(null);
    try {
      await api.restartApp();
    } catch (error) {
      if (!mounted.current) return;
      const reason = (error instanceof Error ? error.message : String(error)).replace(/[.\s]+$/, "");
      setMessage(`Code Hangar couldn't restart by itself (${reason}). Close and reopen it to finish starting over.`);
      setBusy(null);
    }
  };

  if (!status?.waiting) {
    return message ? <p className="start-over-waiting-result" role="status">{message}</p> : null;
  }
  return (
    <>
      <StartOverWaitingNotice keepRecovery={status.keepRecovery} busy={busy} onCancel={() => void cancel()} onRestart={() => void restart()} />
      {message ? <p className="start-over-waiting-result" role="status">{message}</p> : null}
    </>
  );
}
