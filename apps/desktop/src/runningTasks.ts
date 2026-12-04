import { useEffect, useRef, useSyncExternalStore } from "react";

import type { AiTask } from "./aiTasks";
import { pendingFileWrites, pendingFileWritesSummary, subscribeEditLifecycle, type PendingFileWrite } from "./editLifecycle";
import type { AiAppActionRunning, FinalRemoveBatchProgress, MutationProgress, PlanPreviewStatus, ScanStatus } from "./types";
import type { CloseBlocker } from "./useNativeCloseGuard";
import type { DeepScanProgress } from "./views/DeepScanProgressOverlay";
import type { RecoveryRestoreAllProgress } from "./views/RecoveryView";

/**
 * The running-tasks registry: one list of everything Code Hangar is doing or
 * waiting on, read from the places that already hold it (file writes from
 * editLifecycle, the running backup/move/restore/delete from App, scans, the
 * cleanup check, AI requests). It keeps no copy of that state, so the list can
 * never show work that has already ended. Components whose work lives only in
 * their own state (a Second opinion on its way, an AI explanation in What
 * changed) register it here while it runs; the registration ends with them.
 *
 * Only the kinds and ids live here, in the main bundle. The words, the Stop
 * buttons and the panel itself are in views/RunningTasksPanel.tsx, loaded the
 * first time the panel opens.
 */

/** What a task's × does: the same Stop the work's own screen uses. */
export interface RunningTaskStop {
  label: string;
  /** What stopping does, for hover help and, when it asks first, the question. */
  help: string;
  /** Ask first (danger): stopping leaves the work part done. With askCalm, a calm question instead. */
  ask?: boolean;
  askCalm?: boolean;
  /** Stop was already asked for and takes effect at the next safe point. */
  stopping?: boolean;
  /**
   * Read again after the person answers the question: what stopping does now.
   * Different words mean the work moved on while the question was open, so it
   * is asked again with the new words; null means there is nothing to stop.
   */
  recheck?: () => string | null;
  run: () => unknown;
}

/** A task a component registers while its own state says it runs. */
export interface RegisteredRunningTask {
  id: string;
  label: string;
  startedAt?: number;
  stop?: RunningTaskStop;
  /** Why there is no Stop, when there isn't one. */
  cannotStop?: string;
}

export interface RunningTaskSources {
  runningMutation: CloseBlocker | null;
  mutationBusy: boolean;
  mutationProgress: MutationProgress | null;
  restoreAllProgress: RecoveryRestoreAllProgress | null;
  finalRemove: {
    jobId: string | null;
    batchId: string | null;
    executionUnknown: boolean;
    finished: boolean;
    progress: FinalRemoveBatchProgress | null;
    reason: string | null;
  };
  scans: readonly ScanStatus[];
  deepScan: DeepScanProgress | null;
  check: { running: boolean; jobId: string | null; status: PlanPreviewStatus | null; targetLabel: string | null };
  aiTasks: readonly AiTask[];
  aiRequestsWaiting: number;
  startOverWaiting: boolean;
  /** What AI apps are having Code Hangar do now (AI Connector). */
  aiAppActions?: readonly AiAppActionRunning[];
}

/** The existing ways to stop or answer each kind of work. The panel never adds a new one. */
export interface RunningTaskActions {
  stopMutation: () => void;
  stopRestoreAll: () => void;
  stopFinalRemove: () => unknown;
  stopScan: (jobId: string) => unknown;
  stopCheck: () => unknown;
  /** Stops the Codex request on its way (AI Connector only). */
  stopCodex?: () => unknown;
  showDeepScan: () => void;
  /** Find all my projects' Stop, the same one its own panel uses, at any step. */
  stopDeepScan: () => unknown;
  /** The project or folder a scan covers, by name. */
  nameScan?: (jobId: string) => string | null;
  openRecovery: () => void;
  openAiRequests: () => void;
  cancelStartOver: () => unknown;
  /** The person's Stop for an AI app's action (the Stop that kind of work already has). */
  stopAiAppAction?: (id: number) => unknown;
  /** The app's own confirmation dialog; danger asks for a tick first. */
  confirm: (message: string, options: { confirmLabel: string; cancelLabel: string; tone: "primary" | "danger"; acknowledgeLabel?: string }) => Promise<boolean>;
}

export type RunningTaskEntry =
  | { kind: "write"; id: string; write: PendingFileWrite }
  | { kind: "mutation"; id: string }
  | { kind: "deleteRecord"; id: string }
  | { kind: "scan"; id: string; scan: ScanStatus }
  | { kind: "deepScan"; id: string }
  | { kind: "check"; id: string }
  | { kind: "ai"; id: string; task: AiTask }
  | { kind: "aiApp"; id: string; action: AiAppActionRunning }
  | { kind: "aiRequests"; id: string }
  | { kind: "startOver"; id: string }
  | { kind: "registered"; id: string; task: RegisteredRunningTask };

// The same states that hold off Start over and re-scans (rootIsScanning in
// App). The scan backend never reports "queued", so it is not listed: the
// panel shows only scans that really run.
const ACTIVE_SCAN = ["running", "cancelling"];

/** Every task, in a stable order: the things that hold off Start over first. */
export function runningTaskEntries(
  sources: RunningTaskSources,
  writes: readonly PendingFileWrite[] = pendingFileWrites(),
  registered: readonly RegisteredRunningTask[] = registeredRunningTasks()
): RunningTaskEntry[] {
  const entries: RunningTaskEntry[] = writes.map((write, index) => ({ kind: "write", id: `write:${write.startedAt}:${index}`, write }));
  // mutationBusy is also on while an unconfirmed permanent-delete record keeps
  // file actions off with nothing running: that is shown as the record, never
  // as running work. Anything else that keeps it on is shown as running, named
  // or not, so nothing that holds off Start over is ever missing here.
  const recordOnly = sources.finalRemove.executionUnknown && !sources.runningMutation;
  if (sources.runningMutation || (sources.mutationBusy && !recordOnly)) entries.push({ kind: "mutation", id: "mutation" });
  // A record of a delete that may still run is shown on the running delete itself.
  if (recordOnly) entries.push({ kind: "deleteRecord", id: "delete-record" });
  const scanIds = new Set<string>();
  for (const scan of sources.scans) {
    if (!ACTIVE_SCAN.includes(scan.state)) continue;
    scanIds.add(scan.jobId);
    entries.push({ kind: "scan", id: `scan:${scan.jobId}`, scan });
  }
  const deep = sources.deepScan;
  if (deep && deep.phase !== "done" && !(deep.scanJobId && scanIds.has(deep.scanJobId))) entries.push({ kind: "deepScan", id: "deep-scan" });
  if (sources.check.running) entries.push({ kind: "check", id: "check" });
  for (const task of sources.aiTasks) if (task.status === "pending") entries.push({ kind: "ai", id: `ai:${task.key}`, task });
  for (const action of sources.aiAppActions ?? []) entries.push({ kind: "aiApp", id: `ai-app:${action.id}`, action });
  for (const task of registered) entries.push({ kind: "registered", id: `registered:${task.id}`, task });
  if (sources.aiRequestsWaiting > 0) entries.push({ kind: "aiRequests", id: "ai-requests" });
  if (sources.startOverWaiting) entries.push({ kind: "startOver", id: "start-over" });
  return entries;
}

// Tasks registered by components, for work that lives only in their own state.
const registry = new Map<string, RegisteredRunningTask>();
const listeners = new Set<() => void>();
let snapshot: RegisteredRunningTask[] = [];

function emit() {
  snapshot = [...registry.values()];
  for (const listener of listeners) listener();
}
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export function registeredRunningTasks(): RegisteredRunningTask[] {
  return snapshot;
}

/** Registers the task while it is non-null; removes it when it becomes null or the component unmounts. */
export function useRunningTask(task: RegisteredRunningTask | null) {
  const latest = useRef(task);
  latest.current = task;
  const id = task?.id ?? null;
  const shape = task ? `${task.label}\u0000${task.startedAt ?? ""}\u0000${task.stop?.stopping ?? ""}\u0000${task.stop ? 1 : 0}` : null;
  useEffect(() => {
    if (id === null || !latest.current) return;
    // The Stop always reaches the component's current handler, never a stale one.
    const current = latest.current;
    registry.set(id, {
      ...current,
      stop: current.stop ? { ...current.stop, run: () => latest.current?.stop?.run() } : undefined
    });
    emit();
    return () => {
      registry.delete(id);
      emit();
    };
  }, [id, shape]);
}

/** Subscribes to the file writes and the registered tasks, the two module-level sources. */
export function useRunningTaskStores() {
  // The summary string is a stable snapshot; the writes are read fresh with it.
  useSyncExternalStore(subscribeEditLifecycle, pendingFileWritesSummary, pendingFileWritesSummary);
  return useSyncExternalStore(subscribe, registeredRunningTasks, registeredRunningTasks);
}

/** Opens the running-tasks panel from anywhere (a close message, Settings, a tooltip's button). */
export const OPEN_RUNNING_TASKS_EVENT = "codehangar-open-running-tasks";
export function openRunningTasks() {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(OPEN_RUNNING_TASKS_EVENT));
}

/** Said wherever something has to wait: where the person can see it and stop it. */
export const RUNNING_TASKS_POINTER = "The running tasks button at the top of the window shows what is running and stops what is safe to stop.";
