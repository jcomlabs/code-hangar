import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { History, Loader2 } from "lucide-react";

import { pendingFileWrites } from "./editLifecycle";
import { OPEN_RUNNING_TASKS_EVENT, runningTaskEntries, useRunningTaskStores, type RunningTaskActions, type RunningTaskEntry, type RunningTaskSources } from "./runningTasks";

// The panel (its words, Stop buttons and styles) loads the first time it opens.
const RunningTasksPanel = lazy(() => import("./views/RunningTasksPanel"));

/** Where the panel is rendered: the app shell (so its themed styles apply), else the page. */
export function runningTasksPortalTarget(): HTMLElement {
  return document.querySelector<HTMLElement>(".app-shell") ?? document.body;
}

/** Tasks that wait for an answer or a look rather than run. */
export function runningTaskWaits(entry: RunningTaskEntry, sources: RunningTaskSources) {
  return entry.kind === "aiRequests" || entry.kind === "startOver" || entry.kind === "deleteRecord"
    || (entry.kind === "aiApp" && entry.action.wait === "windows_question")
    || (entry.kind === "mutation" && Boolean(sources.runningMutation?.awaitingWindows));
}

/** "2 running", or "1 waiting" when nothing runs. */
export function runningTasksButtonText(entries: readonly RunningTaskEntry[], sources: RunningTaskSources) {
  const waiting = entries.filter((entry) => runningTaskWaits(entry, sources)).length;
  const running = entries.length - waiting;
  return running > 0 ? `${running} running` : `${waiting} waiting`;
}

/**
 * The top-centre button: shown only while something runs or waits. It opens
 * the running-tasks panel, where each task can be stopped (where that's safe)
 * or answered.
 */
export function RunningTasksButton({ sources, actions }: { sources: RunningTaskSources; actions: RunningTaskActions }) {
  const registered = useRunningTaskStores();
  const entries = runningTaskEntries(sources, pendingFileWrites(), registered);
  const [open, setOpen] = useState(false);
  // When each task was first seen, for those that don't say when they started.
  const firstSeen = useRef(new Map<string, number>());
  const seen = firstSeen.current;
  const ids = new Set(entries.map((entry) => entry.id));
  for (const id of seen.keys()) if (!ids.has(id)) seen.delete(id);
  for (const id of ids) if (!seen.has(id)) seen.set(id, Date.now());

  useEffect(() => {
    const show = () => setOpen(true);
    window.addEventListener(OPEN_RUNNING_TASKS_EVENT, show);
    return () => window.removeEventListener(OPEN_RUNNING_TASKS_EVENT, show);
  }, []);

  if (entries.length === 0 && !open) return null;
  const text = entries.length === 0 ? "Nothing running" : runningTasksButtonText(entries, sources);
  const running = entries.some((entry) => !runningTaskWaits(entry, sources));
  return (
    <div className="running-tasks-anchor">
      <button
        type="button"
        className={`toolbar-button running-tasks-button${running ? " is-running" : ""}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={`Running tasks: ${text}`}
        data-help="What Code Hangar is doing now. Open it to stop a task where that's safe."
        onClick={() => setOpen(true)}
      >
        {running ? <Loader2 size={14} className="running-tasks-spin" aria-hidden="true" /> : <History size={14} aria-hidden="true" />}
        <span>{text}</span>
      </button>
      {open ? createPortal(
        // Rendered at the end of .app-shell, like the help popovers, so it opens
        // above any dialog already open (Delete, Find all my projects…) instead
        // of under it in the top bar; its own layer sits above dialog backdrops.
        <Suspense fallback={null}>
          <RunningTasksPanel entries={entries} sources={sources} actions={actions} firstSeen={seen} onClose={() => setOpen(false)} />
        </Suspense>,
        runningTasksPortalTarget()
      ) : null}
    </div>
  );
}
