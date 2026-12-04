export interface FileDraft {
  nodeId: number;
  projectId: number;
  displayName: string;
  /** Display context captured in memory when editing starts; never a disk lookup. */
  projectName?: string;
  projectPath?: string;
  path?: string;
  baseline: string;
  text: string;
}

export type FileDrafts = Readonly<Record<string, FileDraft>>;
export type FileDraftAction =
  | { type: "open"; file: Omit<FileDraft, "text"> }
  | { type: "change"; key: string; text: string }
  | { type: "applied"; key: string; text: string }
  | { type: "restored"; key: string; previousApplied: string; text: string }
  /** "Apply my changes on top": the draft now starts from the file as it is on
   * disk. Refused unless the draft still holds `fromText` on `fromBaseline`. */
  | { type: "rebaseOnDisk"; key: string; baseline: string; text: string; fromText: string; fromBaseline: string }
  | { type: "discard"; key: string }
  | { type: "discard-all" };

export function fileDraftKey(projectId: number, nodeId: number) {
  return `${projectId}:${nodeId}`;
}

export function draftLocation(
  draft: Pick<FileDraft, "projectId" | "nodeId" | "displayName" | "projectName" | "projectPath" | "path">,
  project?: { id: number; name: string; path: string }
) {
  const matchingProject = project?.id === draft.projectId ? project : undefined;
  // Captured context wins if the catalog entry later disappears or changes.
  const name = draft.projectName ?? matchingProject?.name;
  const root = draft.projectPath ?? matchingProject?.path;
  const projectLabel = name
    ? `${name}${root ? ` · ${root}` : ` (project ${draft.projectId})`}`
    : `Project ${draft.projectId}${root ? ` · ${root}` : ""}`;
  const pathLabel = draft.path || `File ${draft.nodeId}`;
  return { projectLabel, pathLabel, title: `${draft.displayName} in ${projectLabel} (${pathLabel})` };
}

/**
 * The file a question is about, said once: "README.md in Alpha
 * (C:\Projects\Alpha\README.md)". draftLocation's title also names the project
 * folder, which the file's own path already starts with, so in a question the
 * folder was read twice.
 */
export function draftQuestionName(
  draft: Pick<FileDraft, "projectId" | "nodeId" | "displayName" | "projectName" | "projectPath" | "path">,
  project?: { id: number; name: string; path: string }
) {
  if (!draft.path) return draftLocation(draft, project).title;
  const name = draft.projectName ?? (project?.id === draft.projectId ? project.name : undefined);
  return name ? `${draft.displayName} in ${name} (${draft.path})` : `${draft.displayName} (${draft.path})`;
}

export function hasDraftChanges(draft: FileDraft) {
  return draft.text !== draft.baseline;
}

export interface LineEndingCounts {
  crlf: number;
  lf: number;
  cr: number;
}

export function countLineEndings(text: string): LineEndingCounts {
  const counts = { crlf: 0, lf: 0, cr: 0 };
  for (const match of text.matchAll(/\r\n|\r|\n/g)) {
    if (match[0] === "\r\n") counts.crlf += 1;
    else if (match[0] === "\r") counts.cr += 1;
    else counts.lf += 1;
  }
  return counts;
}

export function lineEndingKinds(counts: LineEndingCounts) {
  return Number(counts.crlf > 0) + Number(counts.lf > 0) + Number(counts.cr > 0);
}

/** Textareas expose LF for CRLF and legacy CR sources. Preserve any uniform
 * source convention. In a mixed file (FN-6), the lines before and after the
 * changed part keep their own ending and changed or new lines take the ending
 * the file uses most; the mixed-ending notice still says when that changes the
 * file's endings. The backend writes the reviewed bytes exactly, so this is
 * where the endings are kept, and what is reviewed is what is saved. */
export function preserveDraftLineEndings(text: string, baseline: string) {
  const counts = countLineEndings(baseline);
  const kinds = lineEndingKinds(counts);
  if (kinds === 0) return text;
  if (kinds === 1) {
    const ending = counts.crlf > 0 ? "\r\n" : counts.cr > 0 ? "\r" : "\n";
    return text.replace(/\r\n|\r|\n/g, ending);
  }
  if (text.includes("\r")) return text;
  // The BOM is put back separately (preserveDraftBom): compare without it.
  const base = baseline.startsWith("﻿") && !text.startsWith("﻿") ? baseline.slice(1) : baseline;
  const old: Array<[string, string]> = [];
  let start = 0;
  for (const match of base.matchAll(/\r\n|\r|\n/g)) {
    const at = match.index ?? 0;
    old.push([base.slice(start, at), match[0]]);
    start = at + match[0].length;
  }
  const common = counts.crlf >= counts.lf && counts.crlf >= counts.cr ? "\r\n" : counts.lf >= counts.cr ? "\n" : "\r";
  const lines = text.split("\n");
  const last = lines.pop() ?? "";
  let prefix = 0;
  while (prefix < lines.length && prefix < old.length && lines[prefix] === old[prefix][0]) prefix += 1;
  let suffix = 0;
  while (suffix < lines.length - prefix && suffix < old.length - Math.min(prefix, old.length)
    && lines[lines.length - 1 - suffix] === old[old.length - 1 - suffix][0]) suffix += 1;
  // A changed part with as many lines as before keeps each line's ending in place.
  const samePlace = lines.length - prefix - suffix === old.length - prefix - suffix;
  return lines.map((line, index) => line + (index < prefix || samePlace
    ? old[index][1]
    : index >= lines.length - suffix ? old[old.length - (lines.length - index)][1] : common)).join("") + last;
}

/** Replacing visible textarea text is not a request to remove its invisible
 * UTF-8 signature. Keep the original BOM without duplicating one already in
 * the input, and leave an explicitly supplied BOM in a BOM-less draft alone. */
export function preserveDraftBom(text: string, baseline: string) {
  return baseline.startsWith("\uFEFF") && !text.startsWith("\uFEFF") ? `\uFEFF${text}` : text;
}

/** Drafts live only in this WebView's memory. A refreshed preview must never
 * rebase an unsaved edit: the backend compares against these original bytes. */
export function reduceFileDrafts(state: FileDrafts, action: FileDraftAction): FileDrafts {
  if (action.type === "discard-all") return {};
  if (action.type === "open") {
    const key = fileDraftKey(action.file.projectId, action.file.nodeId);
    const current = state[key];
    if (current && (hasDraftChanges(current) || current.baseline === action.file.baseline)) return state;
    return { ...state, [key]: { ...action.file, text: action.file.baseline } };
  }
  const current = state[action.key];
  if (!current) return state;
  if (action.type === "discard") {
    const next = { ...state };
    delete next[action.key];
    return next;
  }
  if (action.type === "change") {
    const text = preserveDraftBom(preserveDraftLineEndings(action.text, current.baseline), current.baseline);
    return { ...state, [action.key]: { ...current, text } };
  }
  if (action.type === "restored") {
    // Restore returns verified bytes, not textarea input. Never normalize them
    // through the convention of the version being undone, or overwrite a draft
    // changed while the confirmation/write was pending.
    return { ...state, [action.key]: { ...current, baseline: action.text,
      text: current.text === action.previousApplied ? action.text : current.text } };
  }
  if (action.type === "rebaseOnDisk") {
    // Typed, saved or discarded since the merge was computed: never overwrite that.
    if (current.text !== action.fromText || current.baseline !== action.fromBaseline) return state;
    return { ...state, [action.key]: { ...current, baseline: action.baseline, text: action.text } };
  }
  return { ...state, [action.key]: { ...current, baseline: action.text } };
}
