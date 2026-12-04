import type { EditableValue, EditableValueSet, EditSnapshotComparison, EditSnapshotRestoreResult, EditSnapshotSummary, FileEditPreview, SessionDiffLine, ValueEditRequest, ValueEditResult } from "./types";

/** Synthetic browser acceptance only. This module has no filesystem, IPC or persistence. */
export interface EditingFixtureFile {
  nodeId: number;
  projectId: number;
  path: string;
  body: string;
}

export interface EditingFixtureStore {
  read: (nodeId: number) => EditingFixtureFile;
  replace: (nodeId: number, expectedBody: string, body: string) => void;
}

const MAX_FILE_BYTES = 256 * 1024;
const MAX_DIFF_LINES = 400;
const MAX_DIFF_BYTES = 32 * 1024;
const utf8 = new TextEncoder();
const byteLength = (text: string) => utf8.encode(text).length;

async function sourceHash(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", utf8.encode(text));
  return `synthetic-sha256:${Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("")}`;
}

function checkSize(body: string) {
  if (byteLength(body) > MAX_FILE_BYTES) throw new Error("Synthetic editor fixture limit: 256 KB per file. No content was changed.");
}

function diff(before: string, after: string) {
  if (before === after) return { addedLines: 0, removedLines: 0, hunks: [], diffTruncated: false };
  const oldLines = before.split("\n");
  const newLines = after.split("\n");
  let prefix = 0;
  while (prefix < oldLines.length && prefix < newLines.length && oldLines[prefix] === newLines[prefix]) prefix++;
  let suffix = 0;
  while (suffix < oldLines.length - prefix && suffix < newLines.length - prefix
    && oldLines[oldLines.length - suffix - 1] === newLines[newLines.length - suffix - 1]) suffix++;
  const removedLines = oldLines.length - prefix - suffix;
  const addedLines = newLines.length - prefix - suffix;
  const lines: SessionDiffLine[] = [];
  let shownBytes = 0;
  let diffTruncated = false;
  const append = (line: SessionDiffLine) => {
    if (lines.length >= MAX_DIFF_LINES || shownBytes + byteLength(line.content) > MAX_DIFF_BYTES) {
      diffTruncated = true;
      return;
    }
    shownBytes += byteLength(line.content);
    lines.push(line);
  };
  for (let index = Math.max(0, prefix - 2); index < prefix; index++) append({ kind: "context", content: oldLines[index], oldLine: index + 1, newLine: index + 1 });
  for (let index = prefix; index < oldLines.length - suffix; index++) append({ kind: "removed", content: oldLines[index], oldLine: index + 1 });
  for (let index = prefix; index < newLines.length - suffix; index++) append({ kind: "added", content: newLines[index], newLine: index + 1 });
  for (let index = 0; index < Math.min(2, suffix); index++) append({ kind: "context", content: oldLines[oldLines.length - suffix + index], oldLine: oldLines.length - suffix + index + 1, newLine: newLines.length - suffix + index + 1 });
  return { addedLines, removedLines, hunks: [{ header: `@@ -${prefix + 1},${removedLines} +${prefix + 1},${addedLines} @@`, oldStart: prefix + 1, newStart: prefix + 1, lines }], diffTruncated };
}

/** Parses only JSON primitives, retaining exact UTF-8 spans. JSON.parse validates syntax first. */
function jsonValues(body: string): EditableValue[] {
  JSON.parse(body);
  const values: EditableValue[] = [];
  let cursor = 0;
  const space = () => { while (/\s/u.test(body[cursor] ?? "") && cursor < body.length) cursor++; };
  const stringEnd = () => {
    cursor++;
    while (cursor < body.length) {
      if (body[cursor++] === "\\") cursor++;
      else if (body[cursor - 1] === '"') return;
    }
  };
  const visit = (path: string, depth: number) => {
    if (depth > 64) throw new Error("Synthetic JSON fixture exceeds the 64-level nesting limit.");
    space();
    if (body[cursor] === "{") {
      cursor++; space();
      while (body[cursor] !== "}") {
        const keyStart = cursor;
        stringEnd();
        const key = JSON.parse(body.slice(keyStart, cursor)) as string;
        space(); cursor++;
        visit(path ? `${path}.${key}` : key, depth + 1);
        space();
        if (body[cursor] !== ",") break;
        cursor++; space();
      }
      cursor++;
      return;
    }
    if (body[cursor] === "[") {
      cursor++; space();
      let index = 0;
      while (body[cursor] !== "]") {
        visit(`${path}[${index++}]`, depth + 1);
        space();
        if (body[cursor] !== ",") break;
        cursor++; space();
      }
      cursor++;
      return;
    }
    const start = cursor;
    if (body[cursor] === '"') stringEnd();
    else while (cursor < body.length && !/[\s,}\]]/u.test(body[cursor])) cursor++;
    const rawValue = body.slice(start, cursor);
    const parsed: unknown = JSON.parse(rawValue);
    if (parsed === null) return;
    const startByte = byteLength(body.slice(0, start));
    const endByte = startByte + byteLength(rawValue);
    const kind = typeof parsed === "string" && /^#(?:[a-f\d]{3}|[a-f\d]{4}|[a-f\d]{6}|[a-f\d]{8})$/iu.test(parsed) ? "color" : typeof parsed;
    values.push({ id: `json:${startByte}:${endByte}`, path: path || "$", label: path || "$", kind, displayValue: String(parsed), rawValue, startByte, endByte });
  };
  visit("", 0);
  return values;
}

export function createEditingFixtureApi(store: EditingFixtureStore) {
  const snapshots: { summary: EditSnapshotSummary; before: string }[] = [];
  let nextSnapshotId = 1;

  const read = (nodeId: number) => {
    const file = store.read(nodeId);
    checkSize(file.body);
    return file;
  };
  const preview = async (nodeId: number, content: string, expectedContent?: string): Promise<FileEditPreview> => {
    const file = read(nodeId);
    checkSize(content);
    if (expectedContent !== undefined && expectedContent !== file.body) throw new Error("Synthetic file changed since this draft was opened. Keep the draft and reload before reviewing.");
    const [beforeHash, afterHash] = await Promise.all([sourceHash(file.body), sourceHash(content)]);
    return {
      nodeId, projectId: file.projectId, beforeHash, afterHash, ...diff(file.body, content),
      validation: { status: "warning", label: "Synthetic browser rehearsal, not backend validation", note: "Exact in-memory text comparison only. No compiler, security policy or disk write was exercised. Diff display is capped at 400 lines / 32 KB." },
      gitContext: { state: "not_repository", label: "Synthetic file, no Git operation", note: "Only fixture text in this browser session can change. Reloading resets it.", otherChangedFiles: 0 }
    };
  };
  const commit = async (nodeId: number, content: string, origin: string, expectedContent: string | undefined, reviewedAfterHash: string | undefined) => {
    if (expectedContent === undefined || !reviewedAfterHash) throw new Error("Synthetic apply requires the original content and reviewed after-hash.");
    const file = read(nodeId);
    const review = await preview(nodeId, content, expectedContent);
    if (review.afterHash !== reviewedAfterHash) throw new Error("Synthetic proposal differs from the reviewed change. Review again before applying.");
    if (review.diffTruncated) throw new Error("Synthetic diff exceeded 400 lines / 32 KB. Use a smaller change; nothing was applied.");
    if (review.beforeHash === review.afterHash) throw new Error("Synthetic file already matches this proposal. Nothing was applied.");
    // The synchronous store CAS also closes races while the hashes were being calculated.
    store.replace(nodeId, file.body, content);
    const summary: EditSnapshotSummary = { id: nextSnapshotId++, nodeId, projectId: file.projectId, path: file.path, origin, createdAt: new Date().toISOString(), status: "verified", bytes: byteLength(file.body), blake3Before: review.beforeHash, blake3After: review.afterHash, restoredAt: null };
    snapshots.push({ summary, before: file.body });
    return { before: file.body, summary };
  };
  const editableValues = async (nodeId: number): Promise<EditableValueSet> => {
    const file = read(nodeId);
    if (!file.path.toLowerCase().endsWith(".json")) throw new Error("Synthetic Values rehearsal supports JSON fixtures only. Other formats require the desktop runtime.");
    return { nodeId, path: file.path, format: "json", sourceHash: await sourceHash(file.body), values: jsonValues(file.body) };
  };
  const valueChange = async (nodeId: number, request: ValueEditRequest) => {
    const file = read(nodeId);
    const set = await editableValues(nodeId);
    if (set.sourceHash !== request.expectedSourceHash) throw new Error("Synthetic Values source changed. Your draft is preserved; reload and resolve the conflict.");
    const value = set.values.find((candidate) => candidate.id === request.valueId);
    if (!value || value.rawValue !== request.expectedRawValue) throw new Error("Synthetic value anchor changed. Review the current field before applying.");
    let replacement: string;
    if (value.kind === "string" || value.kind === "color") replacement = JSON.stringify(request.newValue);
    else {
      const parsed: unknown = JSON.parse(request.newValue);
      if (typeof parsed !== value.kind || (typeof parsed === "number" && !Number.isFinite(parsed))) throw new Error(`Synthetic value requires a ${value.kind}.`);
      replacement = JSON.stringify(parsed);
    }
    const bytes = utf8.encode(file.body);
    const decode = new TextDecoder("utf-8", { fatal: true });
    const content = decode.decode(bytes.slice(0, value.startByte)) + replacement + decode.decode(bytes.slice(value.endByte));
    JSON.parse(content);
    return { file, value, content };
  };
  const snapshot = (snapshotId: number) => {
    const saved = snapshots.find((entry) => entry.summary.id === snapshotId);
    if (!saved) throw new Error("Synthetic previous version was not found in this browser session.");
    read(saved.summary.nodeId);
    return saved;
  };
  return {
    fileEditPreview: preview,
    async writeFileContent(nodeId: number, content: string, origin: "manual" | "restore" = "manual", expectedContent?: string, reviewedAfterHash?: string) {
      // The UI's immediate Undo uses the exact prior bytes returned by this API,
      // not a second proposal. Accept it only for a real synthetic snapshot pair.
      if (origin === "restore" && reviewedAfterHash === undefined && expectedContent !== undefined) {
        const currentHash = await sourceHash(expectedContent);
        if (!snapshots.some((entry) => entry.summary.nodeId === nodeId && entry.before === content && entry.summary.blake3After === currentHash)) {
          throw new Error("Synthetic Undo requires a previously applied version pair from this session.");
        }
        reviewedAfterHash = await sourceHash(content);
      }
      return (await commit(nodeId, content, origin, expectedContent, reviewedAfterHash)).before;
    },
    async editSnapshotsForNode(nodeId: number, limit = 20, beforeId?: number): Promise<EditSnapshotSummary[]> {
      read(nodeId);
      return snapshots
        .filter((entry) => entry.summary.nodeId === nodeId && (beforeId === undefined || entry.summary.id < beforeId))
        .slice()
        .reverse()
        .slice(0, Math.max(0, Math.min(200, limit)))
        .map((entry) => ({ ...entry.summary }));
    },
    async editSnapshotCompare(snapshotId: number): Promise<EditSnapshotComparison> {
      const saved = snapshot(snapshotId);
      const current = read(saved.summary.nodeId);
      return { snapshotId, nodeId: current.nodeId, currentHash: await sourceHash(current.body), ...diff(current.body, saved.before), alreadyCurrent: current.body === saved.before };
    },
    async editSnapshotRestore(snapshotId: number, reviewedCurrentHash?: string): Promise<EditSnapshotRestoreResult> {
      const saved = snapshot(snapshotId);
      const current = read(saved.summary.nodeId);
      if (reviewedCurrentHash !== undefined && await sourceHash(current.body) !== reviewedCurrentHash) {
        throw new Error("The file changed since this comparison. Compare it again before restoring.");
      }
      const result = await commit(current.nodeId, saved.before, "restore", current.body, await sourceHash(saved.before));
      saved.summary.restoredAt = new Date().toISOString();
      return { restoredSnapshotId: snapshotId, safetySnapshotId: result.summary.id, nodeId: current.nodeId, message: "Synthetic previous version restored in browser memory; the prior in-memory text has its own safety snapshot. No disk file changed." };
    },
    editableValues,
    async previewValueEdit(nodeId: number, request: ValueEditRequest): Promise<FileEditPreview> {
      const change = await valueChange(nodeId, request);
      return preview(nodeId, change.content, change.file.body);
    },
    async applyValueEdit(nodeId: number, request: ValueEditRequest, reviewedAfterHash: string): Promise<ValueEditResult> {
      const change = await valueChange(nodeId, request);
      const result = await commit(nodeId, change.content, "value", change.file.body, reviewedAfterHash);
      // Return this operation's exact result even if another caller changes the
      // fixture before the UI reloads. The next load will then expose the drift.
      const value = jsonValues(change.content).find((candidate) => candidate.startByte === change.value.startByte && candidate.path === change.value.path);
      if (!value) throw new Error("Synthetic value was applied, but its updated anchor could not be located. Reload this fixture file.");
      return { nodeId, snapshotId: result.summary.id, sourceHash: result.summary.blake3After!, value, message: "Synthetic value updated in browser memory. No disk file changed." };
    }
  };
}
