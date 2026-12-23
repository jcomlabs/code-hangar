import type { AiTask, AiTaskTarget } from "./aiTasks";

/** One answer that landed somewhere the user was not looking. */
export interface AiCompletionNotice {
  key: string;
  title: string;
  detail: string;
  failed: boolean;
  /** Where to reopen, when the task recorded it. */
  reopen?: AiTaskTarget;
}

/** The pending tasks being watched, as key → the run that was pending. */
export type AiWatchedRuns = ReadonlyMap<string, number>;

/**
 * Which finished AI answers deserve to be announced, given what is on screen.
 *
 * An AI read runs detached from the panel that started it, which is the whole
 * point — you can navigate away and the answer is still there when you come
 * back. The gap was that nothing told you it had arrived: an answer that landed
 * after you closed the panel sat there silently until you happened to reopen it.
 *
 * A notice is produced only for a task this call previously saw pending under
 * the SAME run (so a result already on screen when the shell mounts is never
 * announced, and a restarted task cannot fire twice), and only when its key is
 * not one the open panel is already showing.
 */
export function aiCompletionNotices(
  tasks: readonly AiTask[],
  watched: AiWatchedRuns,
  visibleKeys: ReadonlySet<string>
): { notices: AiCompletionNotice[]; watched: AiWatchedRuns } {
  const next = new Map<string, number>();
  const notices: AiCompletionNotice[] = [];

  for (const task of tasks) {
    // Only the panel's own lenses. A project summary reports itself in the card
    // that asked for it, so announcing it too would be saying the same thing twice.
    if (task.kind !== "explain" && task.kind !== "review") continue;
    if (task.status === "pending") {
      next.set(task.key, task.runId);
      continue;
    }
    if (watched.get(task.key) !== task.runId) continue;
    if (visibleKeys.has(task.key)) continue;
    const lens = task.kind === "review" ? "list of risks to check" : "explanation";
    notices.push({
      key: task.key,
      title: task.status === "error" ? `Couldn't finish the ${lens}` : `Your ${lens} is ready`,
      detail: task.status === "error"
        ? `${task.title}: ${task.error ?? "the AI returned no answer"}`
        : task.title,
      failed: task.status === "error",
      reopen: task.reopen
    });
  }

  return { notices, watched: next };
}
