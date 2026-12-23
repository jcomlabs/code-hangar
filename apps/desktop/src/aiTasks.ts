import { useSyncExternalStore } from "react";

/**
 * A tiny module-level store for in-flight + completed Explain with AI results, shared across the app.
 *
 * Why this exists: an AI call started inside a component (e.g. "Explain this", "Summarize with AI")
 * used to be tied to that component's lifecycle — navigating away while it was "thinking" dropped
 * the result, and the answer vanished when the panel unmounted. Here the promise runs in the
 * module, detached from React, so:
 *   - navigating away never cancels an in-flight request,
 *   - the result persists for the session and reappears when you return,
 *   - both the docked and the floating Explain panel (and the Summarize card) read the same task.
 *
 * Results live in memory for the session only — nothing is written to disk, matching the zero-trace
 * posture of the AI surface.
 */

export type AiTaskKind = "explain" | "review" | "summary";
export type AiTaskStatus = "pending" | "done" | "error";
export type AiLens = "explain" | "review";

/**
 * What an AI panel was pointed at. It lives here rather than in the panel so a
 * finished task can be reopened from anywhere - including the notice that
 * announces an answer which landed while the panel was closed - without the
 * shell having to pull in the lazily-loaded AI chunk.
 */
export type AiTaskTarget =
  | { kind: "file"; nodeId: number; path: string; initialLens?: AiLens }
  | { kind: "text"; nodeId: number; snippet: string; label: string; initialLens?: AiLens };

/** The task key for one target under one lens. The panel and the shell must agree
 *  on this exactly, or the shell would announce an answer you are already reading. */
export function aiExplainKey(target: AiTaskTarget, lens: AiLens): string {
  return target.kind === "file"
    ? `${lens}:file:${target.nodeId}`
    : `${lens}:text:${target.nodeId}:${hashSnippet(target.snippet)}`;
}

/**
 * "Set up Explain with AI" buttons live in lazily-loaded AI panels (Explain, What
 * changed, Project docs, Review & clean), several levels below the shell that owns
 * navigation. They ask the shell to open Settings › AI assistance with a window
 * event instead of threading a callback through every view in between. The shell
 * listens only in the AI Connector edition; in Local the event has no listener.
 */
export const AI_SETUP_REQUEST_EVENT = "codehangar-open-ai-setup";
export type AiSetupSection = "provider" | "second-opinion" | "jev";

let pendingSecondOpinionSetup: "second-opinion" | "jev" | null = null;

export function requestAiSetup(section: AiSetupSection = "provider"): void {
  if (typeof window === "undefined") return;
  pendingSecondOpinionSetup = section === "provider" ? null : section;
  window.dispatchEvent(new CustomEvent<AiSetupSection>(AI_SETUP_REQUEST_EVENT, { detail: section }));
}

/**
 * Keep Explain with AI from opening above a requested Second opinion panel.
 */
export function peekJevSetupFocus(): boolean {
  return pendingSecondOpinionSetup !== null;
}

/** Only the explicit Jev shortcut should open Jev's settings before a default is chosen. */
export function peekSecondOpinionSetupSection() {
  return pendingSecondOpinionSetup;
}

/**
 * General AI (the Explain with AI settings) was saved. The General AI card announces every
 * successful save; the Jev and Second opinion card, on the same page, listens so the General AI
 * destination it shows is never stale. An event, not polling: nothing is read until a save.
 */
export const AI_PROVIDER_CHANGED_EVENT = "codehangar-ai-provider-changed";

/**
 * What waits from AI apps changed. The app's check for waiting requests sends it when it finds a
 * new one, and Settings › AI assistance listens so a request (a key to type, a backup to approve)
 * shows up while that page is already open; the "is asking for your approval" notice is not shown
 * there. A finished permanent delete sends it after closing the AI apps' requests for it, and the
 * app's check then reads again at once, so the count on Settings never waits for its next round.
 */
export const AI_REQUESTS_CHANGED_EVENT = "codehangar-ai-requests-changed";

export function announceAiProviderSaved(): void {
  if (typeof window === "undefined") return;
  window.dispatchEvent(new Event(AI_PROVIDER_CHANGED_EVENT));
}

/** The Second opinion panel clears the request once it has scrolled itself into view. */
export function consumeJevSetupFocus(): boolean {
  const pending = pendingSecondOpinionSetup !== null;
  pendingSecondOpinionSetup = null;
  return pending;
}

export interface AiTask {
  key: string;
  kind: AiTaskKind;
  title: string;
  subtitle?: string;
  status: AiTaskStatus;
  result?: string;
  meta?: string;
  error?: string;
  seq: number;
  runId: number;
  /** Where to go back to when this task's answer is announced elsewhere. */
  reopen?: AiTaskTarget;
  /** When it was sent (pending tasks), for the running-tasks panel. */
  startedAt?: number;
  /** Sent through Codex, which has its own Stop. */
  codex?: boolean;
}

const tasks = new Map<string, AiTask>();
const listeners = new Set<() => void>();
let seq = 0;
let runId = 0;
let snapshot: AiTask[] = [];

function emit(): void {
  snapshot = Array.from(tasks.values());
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function getSnapshot(): AiTask[] {
  return snapshot;
}

export function getAiTask(key: string): AiTask | undefined {
  return tasks.get(key);
}

export function clearAiTask(key: string): void {
  if (tasks.delete(key)) emit();
}

/**
 * Start (or restart) an AI task and run it detached from any component. A task already pending
 * under the same key is left alone, so re-opening a panel mid-think never fires a duplicate send.
 */
export function startAiTask(
  key: string,
  kind: AiTaskKind,
  title: string,
  subtitle: string | undefined,
  runner: () => Promise<{ result: string; meta?: string }>,
  reopen?: AiTaskTarget,
  options: { codex?: boolean } = {}
): void {
  const existing = tasks.get(key);
  if (existing && existing.status === "pending") return;
  const activeRunId = (runId += 1);
  tasks.set(key, { key, kind, title, subtitle, status: "pending", seq: (seq += 1), runId: activeRunId, reopen, startedAt: Date.now(), codex: options.codex });
  emit();
  runner().then(
    ({ result, meta }) => {
      const current = tasks.get(key);
      if (current?.runId !== activeRunId) return;
      tasks.set(key, { key, kind, title, subtitle, status: "done", result, meta, seq: (seq += 1), runId: activeRunId, reopen });
      emit();
    },
    (err: unknown) => {
      const current = tasks.get(key);
      if (current?.runId !== activeRunId) return;
      tasks.set(key, {
        key,
        kind,
        title,
        subtitle,
        status: "error",
        error: err instanceof Error ? err.message : String(err),
        seq: (seq += 1),
        runId: activeRunId,
        reopen
      });
      emit();
    }
  );
}

/** Start a task whose backend can emit bounded text deltas before the final result resolves. */
export function startAiStreamingTask(
  key: string,
  kind: AiTaskKind,
  title: string,
  subtitle: string | undefined,
  runner: (onDelta: (delta: string) => void) => Promise<{ result: string; meta?: string }>,
  reopen?: AiTaskTarget,
  options: { codex?: boolean } = {}
): void {
  const existing = tasks.get(key);
  if (existing && existing.status === "pending") return;
  const activeRunId = (runId += 1);
  tasks.set(key, { key, kind, title, subtitle, status: "pending", result: "", seq: (seq += 1), runId: activeRunId, reopen, startedAt: Date.now(), codex: options.codex });
  emit();
  const onDelta = (delta: string) => {
    if (!delta) return;
    const current = tasks.get(key);
    if (!current || current.runId !== activeRunId || current.status !== "pending") return;
    tasks.set(key, { ...current, result: `${current.result ?? ""}${delta}`, seq: (seq += 1) });
    emit();
  };
  runner(onDelta).then(
    ({ result, meta }) => {
      const current = tasks.get(key);
      if (current?.runId !== activeRunId) return;
      tasks.set(key, {
        key,
        kind,
        title,
        subtitle,
        status: "done",
        result: result || current.result || "",
        meta,
        seq: (seq += 1),
        runId: activeRunId,
        reopen
      });
      emit();
    },
    (err: unknown) => {
      const current = tasks.get(key);
      if (current?.runId !== activeRunId) return;
      tasks.set(key, {
        key,
        kind,
        title,
        subtitle,
        status: "error",
        result: current.result,
        error: err instanceof Error ? err.message : String(err),
        seq: (seq += 1),
        runId: activeRunId,
        reopen
      });
      emit();
    }
  );
}

/** Subscribe to every task. Used by the shell to notice an answer landing while
 *  the panel that asked for it is closed. */
export function useAiTasks(): AiTask[] {
  return useSyncExternalStore(subscribe, getSnapshot);
}

/** Subscribe a component to the task keyed by `key` (or none when `key` is null). */
export function useAiTask(key: string | null): AiTask | undefined {
  const all = useSyncExternalStore(subscribe, getSnapshot);
  if (!key) return undefined;
  return all.find((task) => task.key === key);
}

/** Stable djb2 hash → short hex, for keying a task to the exact selected snippet. */
export function hashSnippet(text: string): string {
  let hash = 5381;
  for (let index = 0; index < text.length; index += 1) {
    hash = ((hash << 5) + hash + text.charCodeAt(index)) | 0;
  }
  return (hash >>> 0).toString(16);
}
