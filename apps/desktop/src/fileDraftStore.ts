import { useSyncExternalStore } from "react";
import { editsPaused } from "./editLifecycle";
import { hasDraftChanges, reduceFileDrafts, type FileDraft, type FileDraftAction, type FileDrafts } from "./fileDrafts";

// WebView-memory only, deliberately outside App's render-error boundary. A
// failed component can unmount without silently destroying the user's drafts.
let snapshot: FileDrafts = {};
const listeners = new Set<() => void>();

export function getFileDraftSnapshot() { return snapshot; }
export function subscribeFileDrafts(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export function dispatchFileDraft(action: FileDraftAction) {
  if ((action.type === "change" || action.type === "rebaseOnDisk") && editsPaused()) return;
  const next = reduceFileDrafts(snapshot, action);
  if (next === snapshot) return;
  snapshot = next;
  for (const listener of listeners) listener();
}
export function useFileDrafts() {
  return [useSyncExternalStore(subscribeFileDrafts, getFileDraftSnapshot, getFileDraftSnapshot), dispatchFileDraft] as const;
}

export async function confirmFileDraftDiscard(key: string, confirm: (draft: FileDraft) => Promise<boolean>) {
  const candidate = snapshot[key];
  if (!candidate || !hasDraftChanges(candidate)) return "missing";
  if (!await confirm(candidate)) return "cancelled";
  // A confirmation for older text must never discard a newer draft.
  if (snapshot[key] !== candidate) return "changed";
  dispatchFileDraft({ type: "discard", key });
  return "discarded";
}
