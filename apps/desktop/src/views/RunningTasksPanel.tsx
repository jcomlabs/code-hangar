import { useCallback, useEffect, useRef, useState } from "react";
import { History, Loader2, X } from "lucide-react";

import { aiAppLabel } from "../aiAppShows";
import { ConceptHelp } from "../BeginnerHelp";
import { canReceiveDialogFocus, DIALOG_FOCUSABLE_SELECTOR } from "../dialogFocus";
import type { RunningTaskActions, RunningTaskEntry, RunningTaskSources, RunningTaskStop } from "../runningTasks";
import type { AiAppActionRunning } from "../types";
import { CHECK_STOP_HELP } from "../unlistedWords";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import { mutationStopHelp } from "./MutationProgress";
import { START_OVER_CANCEL_HELP, START_OVER_WAITING_DETAIL, START_OVER_WAITING_TITLE } from "./StartOverWaitingCard";
import "./running-tasks.css";

/**
 * The running-tasks panel, loaded the first time it opens. Each task is named
 * for the person, with how long it has run and what can be done about it: Stop
 * where the work already has a Stop (and a question first when stopping leaves
 * it part done), a reason where stopping isn't safe, or a link to where the
 * answer is given. Every Stop here is the same one the work's own screen uses.
 */

export interface RunningTaskView {
  id: string;
  label: string;
  detail?: string;
  startedAt?: number;
  /** running: work on its way. waiting: an answer is needed. attention: nothing runs, but something needs a look. */
  tone: "running" | "waiting" | "attention";
  stop?: RunningTaskStop;
  cannotStop?: string;
  link?: { label: string; run: () => unknown };
}

export const WRITE_CANNOT_STOP = "A file can't be stopped halfway through saving, or it could be left broken. It finishes on its own, usually in a moment.";
export const WINDOWS_QUESTION_REASON = "The question is in a Windows window in front of Code Hangar. Answer it there. Nothing has started yet.";
export const FINAL_REMOVE_STOP_HELP = "Code Hangar finishes only the current group of files, which must go together. Everything else stays in the recovery folder, and so do the safety archives.";
export const FINAL_REMOVE_NOT_YET = "Stop isn't possible for a moment, until the permanent delete has started. No other one can start meanwhile.";
export const RESTORE_ALL_STOP_HELP = "Finishes the file being restored now, then stops. Files not started yet stay in the recovery folder.";
export const RESTORE_CANNOT_STOP = "A restore can't be stopped part way, so nothing is left half put back. It finishes on its own.";
export const NOT_STARTED_YET = "Stop appears here as soon as the first file starts.";
export const BUSY_CANNOT_STOP = "It finishes on its own. Start over and other file actions wait for it.";
export const DELETE_RECORD_REASON = "Nothing is running. Press Refresh in Recovery to check how it ended. New permanent deletes and Start over wait until then.";
export const SCAN_STOP_HELP = "Stops this scan at the next safe point. What it already read is kept, and its numbers become at least what's shown.";
export const CHECK_RUN_STOP_HELP = "Stops the cleanup check at its next safe point. Checking changes nothing, so stopping changes nothing either.";
export const DEEP_SCAN_READING_STOP_HELP = "Stops reading your AI apps' project lists. Nothing has been added yet, so stopping changes nothing.";
export const DEEP_SCAN_ADDING_STOP_HELP = "Stops after the project being added now. Projects already added stay added, each one whole, and their files aren't scanned until you press Scan them now. Nothing else is added.";
export const DEEP_SCAN_STARTING_STOP_HELP = "Stops the scan as soon as it has started. The projects stay added.";
// The Local edition has no AI features of its own, so it carries none of their words.
const connectorBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";
export const AI_CANNOT_STOP = connectorBuild ? "An answer that's on its way can't be called back. It keeps going, and Code Hangar tells you when it's ready." : "";
export const CODEX_STOP_HELP = connectorBuild ? "Stops the Codex answer. Text already sent can't be taken back." : "";
// An AI app's action carried out here: why it can't be stopped, or what its Stop does.
export const AI_APP_WAIT_REASONS: Record<string, string> = connectorBuild ? {
  windows_question: "It waits for your answer in a Windows window in front of Code Hangar. Answer No there and nothing is done.",
  program: "A program was started for it. Code Hangar can't watch or stop that program; close it yourself if you need to.",
  ai_answer: "An answer that's on its way can't be called back. It goes to the app when it's ready.",
  short: "It finishes on its own in a moment. Stopping it part way could leave it half done."
} : {};
export const AI_APP_FIND_STOP_HELP = connectorBuild ? "Stops this app's search for projects. It only reads, so nothing changes." : "";
export const AI_APP_BACKUP_STOP_HELP = connectorBuild ? "Stops the backup after the file being copied now. Your files stay where they are; nothing is moved or deleted." : "";

/** "<App name>: <what it is doing>", with the Stop that kind of work has or why there is none. */
export function describeAiAppAction(action: AiAppActionRunning, actions: RunningTaskActions): Omit<RunningTaskView, "id"> {
  const base = { label: `${aiAppLabel(action.appName)}: ${action.description}`, startedAt: action.startedAtMs, tone: action.wait === "windows_question" ? "waiting" as const : "running" as const };
  const help = action.stop === "find_projects" ? AI_APP_FIND_STOP_HELP : action.stop === "backup" ? AI_APP_BACKUP_STOP_HELP : action.stop === "codex" ? CODEX_STOP_HELP : null;
  if (help && actions.stopAiAppAction) {
    return { ...base, stop: { label: "Stop", help, ask: action.stop === "backup", askCalm: action.stop === "backup", run: () => actions.stopAiAppAction?.(action.id) } };
  }
  return { ...base, cannotStop: AI_APP_WAIT_REASONS[action.wait] ?? AI_APP_WAIT_REASONS.short };
}

const ENGINE_PHASES = ["backup", "move", "delete", "recycle"];
// The Delete dialog's own check before anything is deleted (DeleteCheckPhase).
const CHECK_PHASES = ["listing", "checking", "rechecking"];
// Only these have the engine's Stop (cancelMutation); a restore never does.
const ENGINE_TASKS = ["backup", "move", "delete"];

function lowerFirst(text: string) {
  return text ? text[0].toLowerCase() + text.slice(1) : text;
}

/** "12 s", "2 min 5 s", "14 min". */
export function runningFor(ms: number) {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.floor(seconds / 60);
  return seconds % 60 === 0 || minutes >= 10 ? `${minutes} min` : `${minutes} min ${seconds % 60} s`;
}

/**
 * What the engine's Stop does at the step running now, or null when there is
 * no engine step to stop. A check that only reads is stopped without a question.
 */
function engineStopFor(sources: RunningTaskSources): { help: string; ask: boolean } | null {
  const running = sources.runningMutation;
  const progress = sources.mutationProgress;
  if (!progress || !ENGINE_TASKS.includes(running?.task ?? "")) return null;
  if (ENGINE_PHASES.includes(progress.phase)) return { help: mutationStopHelp(progress, running?.deleteMode ?? null), ask: true };
  if (CHECK_PHASES.includes(progress.phase)) return { help: CHECK_STOP_HELP, ask: false };
  return null;
}

/**
 * What Find all my projects' Stop does at the step it is on, or null when it
 * has ended. Reading and a running or starting scan stop without a question;
 * adding asks first, because the projects added so far stay.
 */
function deepScanStopFor(sources: RunningTaskSources): { help: string; ask: boolean } | null {
  const deep = sources.deepScan;
  if (!deep || deep.phase === "done") return null;
  if (deep.phase === "registering") return { help: DEEP_SCAN_ADDING_STOP_HELP, ask: true };
  if (deep.phase === "building") return { help: deep.scanJobId ? SCAN_STOP_HELP : DEEP_SCAN_STARTING_STOP_HELP, ask: false };
  return { help: DEEP_SCAN_READING_STOP_HELP, ask: false };
}

function describeMutation(sources: RunningTaskSources, actions: RunningTaskActions, latest: () => RunningTaskSources): Omit<RunningTaskView, "id"> {
  const running = sources.runningMutation;
  const remove = sources.finalRemove;
  const label = running?.label ?? "Finishing a backup, move, restore or delete";
  const base = { label, startedAt: running?.startedAt, tone: "running" as const };
  const finalRemove = running?.task === "finalRemove";
  const recovery = finalRemove && remove.executionUnknown
    ? { detail: remove.reason ?? undefined, link: { label: "Open Recovery", run: actions.openRecovery } }
    : {};
  if (running?.awaitingWindows || (finalRemove && remove.progress?.phase === "waitingForUac")) {
    return { ...base, tone: "waiting", detail: "Waiting for your answer in a Windows window.", cannotStop: WINDOWS_QUESTION_REASON };
  }
  if (finalRemove) {
    if (remove.jobId && remove.batchId && !remove.finished) {
      return {
        ...base,
        ...recovery,
        stop: { label: "Stop", help: FINAL_REMOVE_STOP_HELP, ask: true, stopping: remove.progress?.phase === "stoppingAfterCurrentTopologyGroup", run: actions.stopFinalRemove }
      };
    }
    return { ...base, ...recovery, cannotStop: FINAL_REMOVE_NOT_YET };
  }
  if (running?.task === "restoreAll" && sources.restoreAllProgress) {
    const progress = sources.restoreAllProgress;
    return {
      ...base,
      detail: `${progress.done} of ${progress.total} done`,
      stop: { label: "Stop after this file", help: RESTORE_ALL_STOP_HELP, ask: true, stopping: progress.stopping, run: actions.stopRestoreAll }
    };
  }
  const engine = engineStopFor(sources);
  if (engine) {
    return {
      ...base,
      stop: {
        label: "Stop",
        help: engine.help,
        // A check that only reads is stopped at once; anything that changes files asks first.
        ask: engine.ask,
        stopping: sources.mutationProgress?.cancelling,
        // The step can change while the question is open (a backup becomes the delete).
        recheck: () => {
          const now = latest();
          return now.mutationProgress?.cancelling ? null : engineStopFor(now)?.help ?? null;
        },
        run: actions.stopMutation
      }
    };
  }
  if (running?.task === "restore") return { ...base, cannotStop: RESTORE_CANNOT_STOP };
  if (running?.task) return { ...base, cannotStop: NOT_STARTED_YET };
  return { ...base, cannotStop: BUSY_CANNOT_STOP };
}

/** The words and the one action for each task. */
export function describeRunningTask(
  entry: RunningTaskEntry,
  sources: RunningTaskSources,
  actions: RunningTaskActions,
  /** The sources as they are now, read again after a question is answered. */
  latest: () => RunningTaskSources = () => sources
): RunningTaskView {
  const id = entry.id;
  switch (entry.kind) {
    case "write":
      return { id, label: entry.write.label, startedAt: entry.write.startedAt, tone: "running", cannotStop: WRITE_CANNOT_STOP };
    case "mutation":
      return { id, ...describeMutation(sources, actions, latest) };
    case "deleteRecord":
      return {
        id,
        label: "A permanent delete Code Hangar can't confirm",
        detail: sources.finalRemove.reason ?? "Code Hangar can't tell how the last permanent delete ended.",
        tone: "attention",
        cannotStop: DELETE_RECORD_REASON,
        link: { label: "Open Recovery", run: actions.openRecovery }
      };
    case "scan": {
      const scan = entry.scan;
      const name = actions.nameScan?.(scan.jobId) ?? null;
      const what = name ?? "your projects";
      return {
        id,
        label: `Scanning ${what}`,
        startedAt: scan.startedAtMs || undefined,
        tone: "running",
        stop: { label: "Stop", help: SCAN_STOP_HELP, stopping: scan.state === "cancelling", run: () => actions.stopScan(scan.jobId) }
      };
    }
    case "deepScan": {
      const base = { id, label: "Finding all your projects", tone: "running" as const, link: { label: "Show progress", run: actions.showDeepScan } };
      const stop = deepScanStopFor(sources);
      if (!stop) return base;
      return {
        ...base,
        stop: {
          label: "Stop",
          help: stop.help,
          ask: stop.ask,
          stopping: Boolean(sources.deepScan?.stopRequested),
          // The step can change while the question is open (adding becomes scanning).
          recheck: () => {
            const now = latest();
            return now.deepScan?.stopRequested ? null : deepScanStopFor(now)?.help ?? null;
          },
          run: actions.stopDeepScan
        }
      };
    }
    case "check": {
      const check = sources.check;
      const label = check.targetLabel ? `Cleanup check of ${check.targetLabel}` : "Cleanup check";
      return check.jobId
        ? { id, label, tone: "running", stop: { label: "Stop", help: CHECK_RUN_STOP_HELP, stopping: check.status?.state === "cancelling", run: actions.stopCheck } }
        : { id, label, tone: "running", cannotStop: "It is starting. Stop appears here in a moment." };
    }
    case "ai": {
      const task = entry.task;
      const label = connectorBuild ? `Asking your AI: ${task.title}` : task.title;
      return task.codex && actions.stopCodex
        ? { id, label, detail: task.subtitle, startedAt: task.startedAt, tone: "running", stop: { label: "Stop", help: CODEX_STOP_HELP, run: actions.stopCodex } }
        : { id, label, detail: task.subtitle, startedAt: task.startedAt, tone: "running", cannotStop: AI_CANNOT_STOP };
    }
    case "aiApp":
      return { id, ...describeAiAppAction(entry.action, actions) };
    case "registered":
      return { ...entry.task, id, tone: "running" };
    case "aiRequests": {
      const count = sources.aiRequestsWaiting;
      return {
        id,
        label: connectorBuild ? `${count} ${count === 1 ? "request" : "requests"} from AI apps waiting for your answer` : `${count} waiting`,
        detail: "Nothing happens until you approve.",
        tone: "waiting",
        link: { label: "Open the request list", run: actions.openAiRequests }
      };
    }
    case "startOver":
      return {
        id,
        label: START_OVER_WAITING_TITLE,
        detail: START_OVER_WAITING_DETAIL,
        tone: "attention",
        stop: { label: "Cancel start over", help: START_OVER_CANCEL_HELP, ask: true, askCalm: true, run: actions.cancelStartOver }
      };
  }
}

/**
 * Presses a task's Stop. Work that would be left part done is asked about
 * first, in the app's own question dialog, with exactly what happens.
 * Returns whether Stop was pressed.
 */
export async function stopRunningTask(task: Pick<RunningTaskView, "label" | "stop">, confirm: RunningTaskActions["confirm"]): Promise<boolean> {
  const stop = task.stop;
  if (!stop || stop.stopping) return false;
  if (stop.ask) {
    const calm = Boolean(stop.askCalm);
    const question = calm ? `${stop.label}?` : `Stop ${lowerFirst(task.label)}?`;
    let help = stop.help;
    // Asked again (a few times at most) when the work moved on to a step whose
    // Stop does something else: the answer always covers what really stops.
    for (let asked = 0; ; asked += 1) {
      const ok = await confirm(`${question}\n\n${help}`, {
        confirmLabel: stop.label,
        cancelLabel: calm ? "Keep it" : "Keep going",
        tone: calm ? "primary" : "danger",
        acknowledgeLabel: calm ? undefined : "I understand it stops part way, as described above."
      });
      if (!ok) return false;
      if (!stop.recheck) break;
      const now = stop.recheck();
      if (now === null) return false;
      if (now === help) break;
      if (asked >= 2) return false;
      help = now;
    }
  }
  await stop.run();
  return true;
}

/**
 * The opener when it can still take focus; otherwise the running-tasks button
 * when it still shows, otherwise the top bar's first control.
 */
export function runningTasksReturnFocus(opener: Element | null, root: ParentNode | null = typeof document === "undefined" ? null : document): HTMLElement | null {
  if (typeof HTMLElement !== "undefined" && opener instanceof HTMLElement && opener.isConnected && canReceiveDialogFocus(opener)) return opener;
  const topbar = root?.querySelector<HTMLElement>(".app-shell .topbar") ?? null;
  if (!topbar) return null;
  // dialogFocusableElements keeps only controls inside a dialog; the top bar is none.
  const focusable = Array.from(topbar.querySelectorAll<HTMLElement>(DIALOG_FOCUSABLE_SELECTOR))
    .filter((element) => element.tabIndex >= 0 && canReceiveDialogFocus(element));
  return focusable.find((element) => element.classList.contains("running-tasks-button")) ?? focusable[0] ?? null;
}

export default function RunningTasksPanel({ entries, sources, actions, firstSeen, onClose }: {
  entries: readonly RunningTaskEntry[];
  sources: RunningTaskSources;
  actions: RunningTaskActions;
  /** When each task was first seen, for tasks that don't say when they started. */
  firstSeen: ReadonlyMap<string, number>;
  onClose: () => void;
}) {
  // Focus goes back to whatever opened the panel. When that is gone (the
  // button hides once the list is empty, a closed question's button), it goes
  // to the top bar's first control instead of being lost.
  const [opener] = useState(() => (typeof document === "undefined" ? null : document.activeElement));
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onClose, () => runningTasksReturnFocus(opener));
  const latestSources = useRef(sources);
  latestSources.current = sources;
  const latest = useCallback(() => latestSources.current, []);
  const [now, setNow] = useState(() => Date.now());
  const [pressed, setPressed] = useState<ReadonlySet<string>>(() => new Set());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const tasks = entries.map((entry) => describeRunningTask(entry, sources, actions, latest));
  const press = async (task: RunningTaskView) => {
    setPressed((current) => new Set(current).add(task.id));
    try {
      await stopRunningTask(task, actions.confirm);
    } finally {
      // The task's own state says "Stopping…" from here; the press only covers the wait.
      setPressed((current) => {
        const next = new Set(current);
        next.delete(task.id);
        return next;
      });
    }
  };
  return (
    <div className="dialog-backdrop running-tasks-backdrop" role="presentation" onMouseDown={onClose}>
      <div
        ref={dialogRef}
        className="command-dialog running-tasks-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="running-tasks-title"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onDialogKeyDown}
      >
        <header className="dialog-header running-tasks-header">
          <div>
            <strong id="running-tasks-title">Running tasks</strong>
            <span>What Code Hangar is doing or waiting on now.</span>
          </div>
          <ConceptHelp concept="runningTasks" />
          <button type="button" className="icon-button" onClick={onClose} aria-label="Close running tasks" data-help="Closes this list. Nothing is stopped.">
            <X size={15} />
          </button>
        </header>
        {tasks.length === 0 ? (
          <p className="running-tasks-empty" role="status">Nothing is running now.</p>
        ) : (
          <ul className="running-tasks-list" aria-live="polite">
            {tasks.map((task) => {
              const since = task.startedAt ?? firstSeen.get(task.id);
              const stopping = task.stop?.stopping || pressed.has(task.id);
              return (
                <li key={task.id} className={`running-task running-task--${task.tone}`}>
                  <span className="running-task-icon" aria-hidden="true">
                    {task.tone === "running" ? <Loader2 size={15} className="running-task-spin" /> : <History size={15} />}
                  </span>
                  <div className="running-task-body">
                    <strong>{task.label}</strong>
                    {task.tone === "running" && since != null ? <span className="running-task-time">{runningFor(now - since)}</span> : null}
                    {task.detail ? <p>{task.detail}</p> : null}
                    {task.stop ? null : task.cannotStop ? <p className="running-task-reason">{task.cannotStop}</p> : null}
                  </div>
                  <div className="running-task-actions">
                    {task.link ? (
                      <button type="button" className="secondary-button compact" onClick={() => { onClose(); void task.link?.run(); }} data-help={`${task.link.label}. Nothing is stopped.`}>
                        {task.link.label}
                      </button>
                    ) : null}
                    {task.stop ? (
                      <button
                        type="button"
                        className="secondary-button compact running-task-stop"
                        disabled={stopping}
                        aria-label={stopping ? `Stopping ${lowerFirst(task.label)}` : `${task.stop.label}: ${lowerFirst(task.label)}`}
                        data-help={task.stop.help}
                        onClick={() => void press(task)}
                      >
                        <X size={13} aria-hidden="true" />
                        {stopping ? (task.stop.askCalm ? "Cancelling…" : "Stopping…") : task.stop.label}
                      </button>
                    ) : null}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}
