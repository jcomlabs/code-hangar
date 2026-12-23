/**
 * How long a long-running action may report the same progress before Code
 * Hangar stops following it and says it can't confirm how it ended. A slow
 * batch that keeps moving is followed for as long as it takes.
 */
export const PROGRESS_STALL_MS = 3 * 60 * 1000;

/**
 * Follows a polled progress snapshot. `observe` returns true only once the
 * snapshot has stayed exactly the same for `stallMs`; any change starts the
 * clock again. It never decides on elapsed time alone.
 */
export function createProgressStallWatch(stallMs: number = PROGRESS_STALL_MS, now: () => number = Date.now) {
  let last: string | null = null;
  let since = now();
  return {
    observe(signature: string): boolean {
      const at = now();
      if (signature !== last) {
        last = signature;
        since = at;
        return false;
      }
      return at - since >= stallMs;
    }
  };
}

/** What counts as progress for a permanent delete batch: its phase, its count and the file it is on. */
export function finalRemoveProgressSignature(progress: {
  batchId?: string | null;
  phase?: string | null;
  total?: number | null;
  completed?: number | null;
  currentPath?: string | null;
} | null | undefined): string {
  if (!progress) return "none";
  return JSON.stringify([progress.batchId ?? null, progress.phase ?? null, progress.total ?? null, progress.completed ?? null, progress.currentPath ?? null]);
}
