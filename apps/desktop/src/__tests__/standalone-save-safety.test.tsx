// Viewer save safety (review round of 26 Sep 2026): real writes hold off
// closing (CH-P1-10), a draft delete says "deleted" only when it was
// (CH-P2-03), and a kept draft is never replaced before it is read, nor by a
// draft save that finishes late (CH-P1-09). Viewer drafts are the person's
// files and are never lost.
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { INITIAL_VIEWER_STATE, viewerDirtyCount, viewerReducer, viewerUnkeptCount, type ViewerAction, type ViewerState } from "../standalone/standaloneSession";
import type { StandaloneDocument } from "../standalone/standaloneTypes";
import type { StandaloneSessionHandle } from "../standalone/useStandaloneSession";
import type { FilePreview } from "../types";
import StandaloneDocumentView, {
  keepViewerDraft,
  readDraftWithin,
  VIEWER_COPY,
  VIEWER_DRAFT_READ_TIMEOUT_MS,
  VIEWER_EDIT_REASONS,
  viewerEditReason,
  type ViewerDraftCounters
} from "../views/StandaloneDocumentView";

const view = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8") as string;
const versions = readFileSync(new URL("../views/StandalonePreviousVersions.tsx", import.meta.url), "utf8") as string;

function slice(source: string, from: string, to: string): string {
  const start = source.indexOf(from);
  expect(start, from).toBeGreaterThan(-1);
  const end = source.indexOf(to, start + from.length);
  expect(end, to).toBeGreaterThan(start);
  return source.slice(start, end);
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

const KEY = "c:/notes/todo.md";

function doc(): StandaloneDocument {
  const preview: FilePreview = {
    nodeId: -1, projectId: -1, path: "C:\\notes\\todo.md", displayPath: "C:\\notes\\todo.md", displayName: "todo.md",
    mode: "rendered", state: "ready", fileKind: "markdown", truncated: false, previewLimitBytes: 1_048_576, wasRevealed: false,
    source: "# Todo\n", renderedHtml: "<h1>Todo</h1>", headings: ["Todo"], links: [], sizeBytes: 7
  };
  return {
    inputPath: "C:\\notes\\todo.md", folder: "C:\\notes", preview, contentHash: "hash-1",
    facts: { encoding: "utf-8", sizeBytes: 7, readOnlyAttribute: false, otherNames: 0 }, editable: true, notEditableReason: null,
    interruptedSave: null
  };
}

function handle(actions: ViewerAction[]): StandaloneSessionHandle {
  const state: ViewerState = actions.reduce(viewerReducer, INITIAL_VIEWER_STATE);
  return {
    session: state.session, dirtyCount: viewerDirtyCount(state), unkeptCount: viewerUnkeptCount(state),
    dispatch: vi.fn(), openFromWindows: vi.fn(), openFolderFromWindows: vi.fn(), openFile: vi.fn(), markResolved: vi.fn(),
    markListUnavailable: vi.fn(), markCheckFailed: vi.fn(), handOff: vi.fn(() => null), isOpenInViewer: vi.fn(() => false),
    hasUnsavedChanges: vi.fn(() => false), expand: vi.fn(), exit: vi.fn(), stateRef: { current: state }
  };
}

function editButton(initialStoredDrafts?: Record<string, null>): string {
  const html = renderToStaticMarkup(createElement(StandaloneDocumentView, {
    viewer: handle([
      { type: "openFile", path: "C:\\notes\\todo.md", resolved: true, seq: 1 },
      { type: "docLoading", key: KEY, seq: 1 },
      { type: "docLoaded", key: KEY, seq: 1, doc: doc() }
    ]),
    mutationAvailable: true,
    requestConfirm: vi.fn(async () => true),
    setStatusText: vi.fn(),
    onExit: vi.fn(),
    onOpenAnotherFile: vi.fn(),
    onAddFolderToProjects: vi.fn(),
    initialStoredDrafts
  })).replace(/&#x27;/g, "'");
  const match = html.match(/<button[^>]*>(?:(?!<\/button>).)*Edit text(?:(?!<\/button>).)*<\/button>/);
  expect(match).not.toBeNull();
  return match![0];
}

afterEach(() => {
  vi.useRealTimers();
});

describe("CH-P1-10: a real Viewer write holds off closing Code Hangar", () => {
  it.each([
    ["the save to the file", view, "const saveToFile", "const keepDraftAfterPutBack", "api.save("],
    ["a put back's write (writingFile)", view, "const writingFile", "const settlePutBack", "return await write()"],
    ["Put back in Previous versions", versions, "async function putBackWith", "async function removeVersion", "await run(expectedHash)"]
  ])("%s takes the write lease inside try, before the write, and always releases it", (_label, source, from, to, command) => {
    const body = slice(source, from, to);
    const acquire = body.indexOf("releaseWrite = beginFileWrite(");
    expect(acquire).toBeGreaterThan(body.indexOf("try {"));
    expect(acquire).toBeLessThan(body.indexOf(command));
    expect(body).toMatch(/finally\s*\{\s*releaseWrite\?\.\(\)/);
  });

  it.each([
    ["Undo last change", "const undoLastSave", "const discardDraft", "api.oldCopyRestore("],
    ["putting back an unfinished save (old copy)", "const putBackInterrupted", "const keepInterrupted", "api.oldCopyRestore("],
    ["putting back an unfinished save (older version)", "const putBackInterrupted", "const keepInterrupted", "api.versionRestore("]
  ])("%s writes only inside writingFile, which holds the lease", (_label, from, to, command) => {
    const body = slice(view, from, to);
    expect(body.indexOf("putBack: () => writingFile(")).toBeGreaterThan(-1);
    expect(body.indexOf("putBack: () => writingFile(")).toBeLessThan(body.indexOf(command));
  });
});

describe("CH-P2-03: deleting a draft says so only when it was deleted", () => {
  it("deletes in Code Hangar's data folder first, and forgets it here only after that succeeded", () => {
    const forget = slice(view, "const forgetStoredDraft", "const storedEntry");
    expect(forget).toContain("Promise<boolean>");
    expect(forget.indexOf("await api.draftDiscard(path)")).toBeGreaterThan(-1);
    expect(forget.indexOf("await api.draftDiscard(path)")).toBeLessThan(forget.indexOf("draftOnDiskRef.current.delete(key)"));
    expect(forget.indexOf("await api.draftDiscard(path)")).toBeLessThan(forget.indexOf("setStoredDrafts("));
    expect(forget).toMatch(/catch \(error\) \{\s*setStatusText\(viewerErrorText\(error\)\);\s*return false;\s*\}/);
    expect(forget).toContain("return true;");
  });

  it("Delete draft announces success only on true, and the draft waits again otherwise", () => {
    const remove = slice(view, "const deleteWaitingDraft", "const continueOlderDraft");
    const check = remove.indexOf("if (!await forgetStoredDraft(tab.key, tab.path))");
    expect(check).toBeGreaterThan(-1);
    expect(check).toBeLessThan(remove.indexOf("Deleted the draft of"));
    expect(remove.slice(check)).toMatch(/draftAppliedRef\.current\.delete\(tab\.key\);\s*return;/);
  });
});

describe("CH-P1-09: a kept draft is never replaced before it is read", () => {
  it("keeps Edit text off, in plain words, while the kept draft is read", () => {
    const base = { mutationAvailable: true, resolved: true, listUnavailable: false, doc: doc() };
    expect(viewerEditReason({ ...base, readingDraft: true })).toBe(VIEWER_EDIT_REASONS.readingDraft);
    expect(viewerEditReason({ ...base, readingDraft: false })).toBeNull();
    // Every other reason is said first.
    expect(viewerEditReason({ ...base, mutationAvailable: false, readingDraft: true })).toBe(VIEWER_EDIT_REASONS.edition);
    expect(viewerEditReason({ ...base, resolved: false, readingDraft: true })).toBe(VIEWER_EDIT_REASONS.checking);
    expect(VIEWER_EDIT_REASONS.readingDraft).toBe("Code Hangar is still reading the draft it keeps for this file. Edit text turns on once it has.");
  });

  it("shows Edit text off on a file whose draft isn't read yet, and on once it is", () => {
    const pending = editButton();
    expect(pending).toContain("disabled");
    expect(pending).toContain(VIEWER_EDIT_REASONS.readingDraft);
    expect(editButton({ [KEY]: null })).not.toContain("disabled");
  });

  it("never saves over or deletes a draft before its read settled", () => {
    const persist = slice(view, "const persistDraft", "const forgetStoredDraft");
    expect(persist.indexOf("!draftReadSettled(key)")).toBeGreaterThan(-1);
    expect(persist.indexOf("!draftReadSettled(key)")).toBeLessThan(persist.indexOf("api.draftSave("));
    const forget = slice(view, "const forgetStoredDraft", "const storedEntry");
    expect(forget.indexOf("!draftReadSettled(key)")).toBeGreaterThan(-1);
    expect(forget.indexOf("!draftReadSettled(key)")).toBeLessThan(forget.indexOf("api.draftDiscard("));
    const settled = slice(view, "const draftReadSettled", "const resetDraftRead");
    expect(settled).toContain("draftReadRef.current.has(key) && !draftPendingRef.current.has(key)");
    // Closing a tab deletes its draft (after "Discard and close") before its read is reset.
    const close = slice(view, "const closeTab", "const onSurfaceKeyDown");
    expect(close.indexOf("if (!kept) await forgetStoredDraft(")).toBeLessThan(close.indexOf("resetDraftRead(target.key)"));
  });

  it("reads the draft with a time limit, and only the newest read settles it", () => {
    const read = slice(view, "api.draftRead(path)", "const bumpDraftGeneration");
    const effect = slice(view, "const token = (draftReadTokenRef.current[key] ?? 0) + 1;", "const bumpDraftGeneration");
    expect(effect).toContain("readDraftWithin(() => api.draftRead(path))");
    expect(effect).toContain("draftPendingRef.current.add(key);");
    expect(read.match(/if \(!settle\(\)\) return;/g)).toHaveLength(2);
  });

  it("a read that hangs counts as unreadable after the time limit, and its late answer is ignored", async () => {
    vi.useFakeTimers();
    const hung = deferred<string>();
    const result = readDraftWithin(() => hung.promise).then((value) => ({ value }), (error: Error) => ({ error: error.message }));
    await vi.advanceTimersByTimeAsync(VIEWER_DRAFT_READ_TIMEOUT_MS - 1);
    let settled = false;
    void result.then(() => { settled = true; });
    await Promise.resolve();
    expect(settled).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    expect(await result).toEqual({ error: "reading it took longer than 10 seconds" });
    hung.resolve("late draft");
    await Promise.resolve();
    expect(await result).toEqual({ error: "reading it took longer than 10 seconds" });
    // An unreadable draft is kept, and the person is told so.
    expect(VIEWER_COPY.draftUnreadable("todo.md", "reading it took longer than 10 seconds")).toContain("won't save over it or delete it");
  });

  it("a read that answers in time passes its answer or its error through", async () => {
    await expect(readDraftWithin(() => Promise.resolve("draft"), 50)).resolves.toBe("draft");
    await expect(readDraftWithin(() => Promise.reject(new Error("access denied")), 50)).rejects.toThrow("access denied");
  });

  it("reads an unreadable draft again only when nothing is unsaved, so typed text can't win over it unseen", () => {
    const setMode = slice(view, "const setMode", "const saveDraftNow");
    expect(setMode).toContain("storedDrafts[tab.key] === DRAFT_UNREADABLE && viewerDraftDirty(draft)");
    expect(setMode.indexOf("VIEWER_COPY.draftRereadNeedsNoChanges(tab.name)")).toBeLessThan(setMode.indexOf("resetDraftRead(key)"));
    const apply = slice(view, "// Edit text continues a waiting draft where it was left.", "// Scroll to the section");
    expect(apply).not.toContain("Text typed before the draft was read wins");
    expect(apply).toContain("Editing stays off until the kept draft is read");
  });
});

describe("CH-P1-09: a draft save that finishes late never deletes a newer draft", () => {
  it("a settled save leaves what it wrote when a newer draft save started since", async () => {
    const counters: ViewerDraftCounters = { generation: {}, started: {} };
    const discard = vi.fn(async () => undefined);
    const older = deferred<string>();
    const newer = deferred<string>();
    const olderSave = keepViewerDraft(counters, KEY, () => older.promise, discard);
    // Saved to the file (or discarded) meanwhile, then typing starts a new draft.
    counters.generation[KEY] = 1;
    const newerSave = keepViewerDraft(counters, KEY, () => newer.promise, discard);
    newer.resolve("10:02");
    expect(await newerSave).toBe("10:02");
    older.resolve("10:01");
    expect(await olderSave).toBeNull();
    expect(discard).not.toHaveBeenCalled();
  });

  it("a settled save with nothing newer removes the draft it wrote", async () => {
    const counters: ViewerDraftCounters = { generation: {}, started: {} };
    const discard = vi.fn(async () => undefined);
    const pending = deferred<string>();
    const save = keepViewerDraft(counters, KEY, () => pending.promise, discard);
    counters.generation[KEY] = 1;
    pending.resolve("10:01");
    expect(await save).toBeNull();
    expect(discard).toHaveBeenCalledTimes(1);
  });

  it("a save that wasn't settled keeps its draft", async () => {
    const counters: ViewerDraftCounters = { generation: {}, started: {} };
    const discard = vi.fn(async () => undefined);
    await expect(keepViewerDraft(counters, KEY, async () => "10:03", discard)).resolves.toBe("10:03");
    expect(discard).not.toHaveBeenCalled();
  });
});
