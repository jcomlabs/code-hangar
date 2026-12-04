import { useMemo, useSyncExternalStore } from "react";
import type { EditableValue, EditableValueSet } from "./types";
import { editsPaused } from "./editLifecycle";

export interface ValueDraft {
  key: string;
  originalSourceHash: string;
  originalValue: EditableValue;
  expectedSourceHash: string;
  value: EditableValue;
  text: string;
  conflict: string | null;
}

export interface ValueDraftFile {
  projectId: number;
  nodeId: number;
  path: string;
  drafts: ValueDraft[];
}

export interface ValueDraftSummary {
  projectId: number;
  nodeId: number;
  path: string;
  displayName: string;
  draftCount: number;
  conflictCount: number;
}

export interface KnownValueApply {
  draftKey: string;
  beforeHash: string;
  afterHash: string;
  beforeValue: EditableValue;
  afterValue: EditableValue;
}

export type ValueDraftSnapshot = Readonly<Record<string, ValueDraftFile>>;
let snapshot: ValueDraftSnapshot = {};
const listeners = new Set<() => void>();
let draftSequence = 0;

const fileKey = (projectId: number, nodeId: number) => `${projectId}:${nodeId}`;
const sameValue = (left: EditableValue, right: EditableValue) => left.path === right.path
  && left.kind === right.kind && left.rawValue === right.rawValue
  && left.displayValue === right.displayValue
  && left.startByte === right.startByte && left.endByte === right.endByte;

/** Ordinary reloads never rebase. Only one known successful apply can move an unchanged sibling anchor. */
export function reconcileValueDraftFile(file: ValueDraftFile, loaded: EditableValueSet | null, applied?: KnownValueApply): ValueDraftFile {
  const drafts = file.drafts.filter((draft) => draft.key !== applied?.draftKey).map((draft) => {
    if (draft.conflict) return draft;
    if (loaded?.sourceHash === draft.expectedSourceHash) {
      const value = loaded.values.find((candidate) => candidate.id === draft.value.id && sameValue(candidate, draft.value));
      return value ? draft : { ...draft, conflict: "This value changed, or moved in the file. Your text is kept here." };
    }
    if (applied && loaded?.sourceHash === applied.afterHash && draft.expectedSourceHash === applied.beforeHash) {
      const delta = (applied.afterValue.endByte - applied.afterValue.startByte)
        - (applied.beforeValue.endByte - applied.beforeValue.startByte);
      const before = draft.value.endByte <= applied.beforeValue.startByte;
      const after = draft.value.startByte >= applied.beforeValue.endByte;
      if (before || after) {
        const shifted = {
          ...draft.value,
          startByte: draft.value.startByte + (after ? delta : 0),
          endByte: draft.value.endByte + (after ? delta : 0)
        };
        const matches = loaded.values.filter((candidate) => sameValue(candidate, shifted));
        if (matches.length === 1) {
          return { ...draft, value: matches[0], expectedSourceHash: loaded.sourceHash };
        }
      }
    }
    return { ...draft, conflict: "The file changed after you started editing this value. Your text is kept here; compare it with the field further down before typing it again." };
  });
  return { ...file, path: loaded?.path ?? file.path, drafts };
}

function publish(next: ValueDraftSnapshot) {
  snapshot = next;
  for (const listener of listeners) listener();
}

function put(file: ValueDraftFile) {
  const key = fileKey(file.projectId, file.nodeId);
  const next = { ...snapshot };
  if (file.drafts.length > 0) next[key] = file;
  else delete next[key];
  publish(next);
}

export function setValueDraft(projectId: number, set: EditableValueSet, value: EditableValue, text: string) {
  if (editsPaused()) return;
  const key = fileKey(projectId, set.nodeId);
  const file = snapshot[key] ?? { projectId, nodeId: set.nodeId, path: set.path, drafts: [] };
  const current = file.drafts.find((draft) => !draft.conflict && draft.expectedSourceHash === set.sourceHash && sameValue(draft.value, value));
  const remaining = file.drafts.filter((draft) => draft !== current);
  if (text !== value.displayValue) {
    remaining.push(current ? { ...current, text } : {
      key: `${set.sourceHash}:${value.id}:${++draftSequence}`,
      originalSourceHash: set.sourceHash,
      originalValue: { ...value },
      expectedSourceHash: set.sourceHash,
      value: { ...value },
      text,
      conflict: null
    });
  }
  put({ ...file, drafts: remaining });
}

export function reconcileValueDrafts(projectId: number, set: EditableValueSet) {
  const file = snapshot[fileKey(projectId, set.nodeId)];
  if (file) put(reconcileValueDraftFile(file, set));
}

export function completeValueDraftApply(projectId: number, nodeId: number, applied: KnownValueApply, loaded: EditableValueSet | null) {
  const file = snapshot[fileKey(projectId, nodeId)];
  if (file) put(reconcileValueDraftFile(file, loaded, applied));
}

export function discardValueDrafts(projectId: number, nodeId: number, draftKey?: string) {
  const file = snapshot[fileKey(projectId, nodeId)];
  if (file) put({ ...file, drafts: draftKey ? file.drafts.filter((draft) => draft.key !== draftKey) : [] });
}

export function discardAllValueDrafts() { publish({}); }
export function getValueDraftSnapshot() { return snapshot; }
export function subscribeValueDrafts(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useValueDraftFile(projectId: number, nodeId: number) {
  const current = useSyncExternalStore(subscribeValueDrafts, getValueDraftSnapshot, getValueDraftSnapshot);
  return current[fileKey(projectId, nodeId)] ?? null;
}

/** Metadata for the app-wide pending-drafts list and native close warning; draft text stays in memory. */
export function useValueDraftSummaries(): ValueDraftSummary[] {
  const current = useSyncExternalStore(subscribeValueDrafts, getValueDraftSnapshot, getValueDraftSnapshot);
  return useMemo(() => Object.values(current).map((file) => ({
    projectId: file.projectId,
    nodeId: file.nodeId,
    path: file.path,
    displayName: file.path.split(/[\\/]/).pop() ?? "file",
    draftCount: file.drafts.length,
    conflictCount: file.drafts.filter((draft) => draft.conflict).length
  })), [current]);
}
