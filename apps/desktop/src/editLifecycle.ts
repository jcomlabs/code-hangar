// Session-only lifecycle coordination, not an authorization policy. Native close
// must not race a keystroke or an already-started file write.
//
// Every write is recorded with a human label ("Saving notes.md"), so anything
// that has to wait for writes - closing the window above all - can say exactly
// which file it is waiting for instead of "a file".
export interface PendingFileWrite { label: string; startedAt: number }

let closing = false;
let nextWriteId = 0;
const writes = new Map<number, PendingFileWrite>();
let closeProtectionReady = false;
const listeners = new Set<() => void>();

function notify() { for (const listener of listeners) listener(); }
export function subscribeEditLifecycle(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export function setEditClosing(value: boolean) {
  if (closing === value) return;
  closing = value;
  notify();
}
export function setEditCloseReady(value: boolean) {
  if (closeProtectionReady === value) return;
  closeProtectionReady = value;
  notify();
}
export function editsPaused() { return closing; }
export function hasPendingFileWrites() { return writes.size > 0; }
/** The writes still running, oldest first. Copies: callers can't alter the record. */
export function pendingFileWrites(): PendingFileWrite[] {
  return [...writes.values()].map((write) => ({ ...write }));
}

/** "saving notes.md; undoing your last save" - a stable string, safe as a useSyncExternalStore snapshot. Empty when nothing is written. */
export function pendingFileWritesSummary() {
  return [...writes.values()].map((write) => write.label.charAt(0).toLowerCase() + write.label.slice(1)).join("; ");
}

/** The last part of a path, for a write's label; "this file" when the path isn't known. */
export function fileNameForWrite(path: string | null | undefined) {
  const name = path?.split(/[\\/]/).filter(Boolean).pop();
  return name || "this file";
}

/** Starts a file write named for the person ("Saving notes.md"). The returned release is idempotent. */
export function beginFileWrite(label: string) {
  if (closing) throw new Error("Finish the close confirmation first. No file was changed.");
  if (!closeProtectionReady) throw new Error("File changes are waiting for window-close protection to start. Keep this window open and try again in a moment. No file was changed.");
  const id = ++nextWriteId;
  writes.set(id, { label: label.trim() || "Saving a file", startedAt: Date.now() });
  notify();
  let released = false;
  return () => {
    if (released) return;
    released = true;
    writes.delete(id);
    notify();
  };
}
