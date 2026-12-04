// (7) Text typed while a close or a put back is pending is never lost.
// (8) In a folder that tells letter case apart, Notas.md and notas.md are two files.
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { viewerHandOffQuestion, viewerPathFoldKey, viewerPathKey } from "../standalone/standaloneRouting";
import { viewerCaseTwinEditing, viewerLinkShowsDocument, viewerPutBackKeepsTyping } from "../standalone/viewerDocumentRules";
import {
  INITIAL_VIEWER_STATE,
  listingKey,
  viewerCaseTwinKeys,
  viewerDirtyCount,
  viewerHasUnsavedChanges,
  viewerReducer,
  viewerTabMode,
  viewerUnkeptCount,
  viewerUnsavedFileNames,
  withListedFileSize,
  type ViewerAction,
  type ViewerListing,
  type ViewerState
} from "../standalone/standaloneSession";
import type { StandaloneDocument } from "../standalone/standaloneTypes";
import type { StandaloneSessionHandle } from "../standalone/useStandaloneSession";
import type { FilePreview } from "../types";
import { viewerFolderContains } from "../views/StandaloneAddToProjectsDialog";
import StandaloneDocumentView, { runViewerCloseFlow, VIEWER_COPY, VIEWER_EDIT_REASONS, viewerEditReason } from "../views/StandaloneDocumentView";
import { StandaloneFolderList } from "../views/StandaloneFolderList";
import { PreviewPane } from "../views/project-center/PreviewPane";

const view = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8") as string;
const versions = readFileSync(new URL("../views/StandalonePreviousVersions.tsx", import.meta.url), "utf8") as string;

function slice(source: string, from: string, to: string): string {
  const start = source.indexOf(from);
  expect(start, from).toBeGreaterThan(-1);
  const end = source.indexOf(to, start + from.length);
  expect(end, to).toBeGreaterThan(start);
  return source.slice(start, end);
}

function run(actions: ViewerAction[], start: ViewerState = INITIAL_VIEWER_STATE): ViewerState {
  return actions.reduce(viewerReducer, start);
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

const UPPER = "C:\\dev\\lx\\Notas.md";
const LOWER = "C:\\dev\\lx\\notas.md";
const UPPER_KEY = viewerPathKey(UPPER);
const LOWER_KEY = viewerPathKey(LOWER);

function editing(key: string, baseline: string, typed?: string): ViewerAction[] {
  return [
    { type: "editOn", key },
    { type: "draftStart", key, baseline, baselineHash: `h-${baseline}` },
    ...(typed === undefined ? [] : [{ type: "draftChange", key, text: typed } as ViewerAction])
  ];
}

describe("(8) Notas.md and notas.md are two files", () => {
  it("open as two tabs, each with its own draft", () => {
    let state = run([
      { type: "openFile", path: UPPER, resolved: true, seq: 1 },
      { type: "openFile", path: LOWER, resolved: true, seq: 2 }
    ]);
    expect(UPPER_KEY).not.toBe(LOWER_KEY);
    expect(state.session!.tabs.map((tab) => tab.name)).toEqual(["Notas.md", "notas.md"]);
    state = run([...editing(UPPER_KEY, "upper\n", "upper typed\n"), ...editing(LOWER_KEY, "lower\n")], state);
    expect(state.session!.drafts[UPPER_KEY].text).toBe("upper typed\n");
    expect(state.session!.drafts[LOWER_KEY]).toMatchObject({ baseline: "lower\n", text: "lower\n" });
    // Saving one never touches the other's draft.
    state = viewerReducer(state, { type: "saved", key: UPPER_KEY, content: "upper typed\n", afterHash: "h-2", oldCopyHash: "h-old" });
    expect(state.session!.drafts[LOWER_KEY].text).toBe("lower\n");
    expect(state.session!.lastSaved[LOWER_KEY]).toBeUndefined();
    // Closing one leaves the other open, with its draft.
    state = viewerReducer(state, { type: "close", key: UPPER_KEY });
    expect(state.session!.tabs.map((tab) => tab.key)).toEqual([LOWER_KEY]);
    expect(state.session!.drafts[LOWER_KEY]).toBeDefined();
  });

  it("marks only the exact path as outside your projects; a project hand-off covers both spellings", () => {
    let state = run([
      { type: "openFile", path: UPPER, resolved: false, seq: 1 },
      { type: "openFile", path: LOWER, resolved: false, seq: 2 }
    ]);
    state = viewerReducer(state, { type: "markResolved", path: LOWER });
    expect(state.session!.tabs.map((tab) => tab.resolved)).toEqual([false, true]);
    // Read-only is the careful side: a project file is never edited in Viewer under another case.
    state = viewerReducer(state, { type: "inProject", path: UPPER, projectRoot: "C:\\dev\\lx" });
    expect(state.session!.tabs.map((tab) => tab.projectRoot)).toEqual(["C:\\dev\\lx", "C:\\dev\\lx"]);
    expect(viewerCaseTwinKeys(state.session, "c:/DEV/lx/NOTAS.md")).toEqual([UPPER_KEY, LOWER_KEY]);
  });

  it("a hand-off never drops unsaved changes held under another letter case", () => {
    let state = run([
      { type: "openFile", path: UPPER, resolved: true, seq: 1 },
      { type: "openFile", path: LOWER, resolved: true, seq: 2 },
      ...editing(LOWER_KEY, "a\n", "a typed\n")
    ]);
    expect(viewerHasUnsavedChanges(state, UPPER)).toBe(true);
    expect(viewerTabMode(state, "C:\\DEV\\LX\\NOTAS.MD")).toBe("rendered");
    state = viewerReducer(state, { type: "handOff", path: UPPER });
    expect(state.session!.drafts[LOWER_KEY].text).toBe("a typed\n");
    state = viewerReducer(state, { type: "handOff", path: UPPER, discardChanges: true });
    expect(state.session).toBeNull();
  });

  it("the hand-off question names the file whose changes would go, not the one opening", () => {
    const state = run([
      { type: "openFile", path: UPPER, resolved: true, seq: 1 },
      { type: "openFile", path: LOWER, resolved: true, seq: 2 },
      ...editing(LOWER_KEY, "a\n", "a typed\n")
    ]);
    expect(viewerUnsavedFileNames(state, UPPER)).toEqual(["notas.md"]);
    expect(viewerHandOffQuestion(viewerUnsavedFileNames(state, UPPER), "lx")).toMatch(/^notas\.md has changes/);
    expect(viewerHandOffQuestion(["Notas.md", "notas.md"], "lx")).toMatch(/^Notas\.md and notas\.md have changes/);
    expect(viewerHandOffQuestion("Notas.md", "lx")).toMatch(/^Notas\.md has changes/);
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(slice(app, "const unsavedInViewer = viewerHasUnsavedChanges(path)", "handOffFromViewer(path")).toContain("viewerHandOffQuestion(unsavedNames.length > 0 ? unsavedNames : fileName");
  });

  it("a case twin's shared draft is read again once the other tab stops holding it", () => {
    const reread = slice(view, "const caseTwinHeldRef", "// Edit text continues a waiting draft");
    expect(reread).toContain("twinRereadRef.current.add(key)");
    expect(reread).toContain("resetDraftRead(key)");
    const apply = slice(view, "// Edit text continues a waiting draft", "// Scroll to the section");
    expect(apply.indexOf("twinRereadRef.current.has(tab.key)")).toBeLessThan(apply.indexOf("draftAppliedRef.current.add(tab.key)"));
    expect(view).toMatch(/\[api, docReady, mutationAvailable, readingDraft, setStatusText, tab\]/);
  });

  it("lists, highlights and refreshes sizes per exact name", () => {
    expect(listingKey("c:/dev/lx", "Docs")).not.toBe(listingKey("c:/dev/lx", "docs"));
    const listing: ViewerListing = { status: "ready", error: null, listing: { root: "C:\\dev\\lx", hiddenCount: 0, truncated: false, entries: [
      { name: "Notas.md", relativePath: "Notas.md", path: UPPER, kind: "file", openable: true, expandable: false, sizeBytes: 10 },
      { name: "notas.md", relativePath: "notas.md", path: LOWER, kind: "file", openable: true, expandable: false, sizeBytes: 20 }
    ] } };
    const listings = { [listingKey("c:/dev/lx", "")]: listing };
    const refreshed = withListedFileSize(listings, LOWER_KEY, 99);
    expect(refreshed[listingKey("c:/dev/lx", "")].listing!.entries.map((entry) => entry.sizeBytes)).toEqual([10, 99]);
    const html = renderToStaticMarkup(createElement(StandaloneFolderList, {
      place: { key: "c:/dev/lx", root: "C:\\dev\\lx", kind: "folder", startingFileChosen: true },
      listings, expanded: {}, activeKey: LOWER_KEY, onOpen: vi.fn(), onExpand: vi.fn()
    }));
    expect(html.match(/viewer-folder-row active/g)).toHaveLength(1);
    expect(html).toMatch(/aria-selected="true"><button[^>]*class="viewer-folder-row active"[^>]*>(?:(?!<\/button>).)*notas\.md/);
  });

  it("keeps case-insensitive merging only where it is harmless", () => {
    expect(viewerPathFoldKey(UPPER)).toBe(viewerPathFoldKey(LOWER));
    // Whether a chosen project folder holds the file: offering a folder is confirmed by the person.
    expect(viewerFolderContains("c:\\DEV", UPPER)).toBe(true);
    // The link-to-this-document check compares the exact path, or the backend's identity (never letter case aside).
    expect(slice(view, "const followLink", "const onSurfaceClick")).toContain("if (viewerLinkShowsDocument(resolved, tab)) {");
    expect(viewerLinkShowsDocument({ path: LOWER }, { key: UPPER_KEY })).toBe(false);
  });

  it("two tabs that may be one file never both hold unsaved changes", () => {
    let state = run([
      { type: "openFile", path: UPPER, resolved: true, seq: 1 },
      { type: "openFile", path: LOWER, resolved: true, seq: 2 },
      ...editing(UPPER_KEY, "x\n"),
      ...editing(LOWER_KEY, "x\n")
    ]);
    // Nothing unsaved yet: both may edit.
    expect(viewerCaseTwinEditing(state.session, UPPER_KEY)).toBeNull();
    expect(viewerCaseTwinEditing(state.session, LOWER_KEY)).toBeNull();
    state = viewerReducer(state, { type: "draftChange", key: LOWER_KEY, text: "x typed\n" });
    expect(viewerCaseTwinEditing(state.session, UPPER_KEY)?.key).toBe(LOWER_KEY);
    expect(viewerCaseTwinEditing(state.session, LOWER_KEY)).toBeNull();
    // Both with unsaved changes (a Reopen): the one opened first wins, so one stays editable.
    state = viewerReducer(state, { type: "draftChange", key: UPPER_KEY, text: "y\n" });
    expect(viewerCaseTwinEditing(state.session, UPPER_KEY)).toBeNull();
    expect(viewerCaseTwinEditing(state.session, LOWER_KEY)?.key).toBe(UPPER_KEY);
    // An unrelated file is never held back.
    state = run([{ type: "openFile", path: "C:\\dev\\lx\\other.md", resolved: true, seq: 3 }], state);
    expect(viewerCaseTwinEditing(state.session, viewerPathKey("C:\\dev\\lx\\other.md"))).toBeNull();
  });

  it("Edit text says why it is off while the other spelling holds unsaved changes", () => {
    const docPreview: FilePreview = {
      nodeId: -1, projectId: -1, path: UPPER, displayPath: UPPER, displayName: "Notas.md", mode: "rendered", state: "ready", fileKind: "markdown",
      truncated: false, previewLimitBytes: 1_048_576, wasRevealed: false, source: "# N\n", renderedHtml: "<h1>N</h1>", headings: ["N"], links: [], sizeBytes: 4
    };
    const doc: StandaloneDocument = { inputPath: UPPER, folder: "C:\\dev\\lx", preview: docPreview, contentHash: null, facts: { encoding: "utf-8", sizeBytes: 4 }, editable: true, notEditableReason: null, interruptedSave: null };
    const state = run([
      { type: "openFile", path: LOWER, resolved: true, seq: 1 },
      ...editing(LOWER_KEY, "a\n", "a typed\n"),
      { type: "openFile", path: UPPER, resolved: true, seq: 2 },
      { type: "docLoading", key: UPPER_KEY, seq: 1 },
      { type: "docLoaded", key: UPPER_KEY, seq: 1, doc }
    ]);
    const handle: StandaloneSessionHandle = {
      session: state.session, dirtyCount: viewerDirtyCount(state), unkeptCount: viewerUnkeptCount(state), dispatch: vi.fn(),
      openFromWindows: vi.fn(), openFolderFromWindows: vi.fn(), openFile: vi.fn(), markResolved: vi.fn(), markListUnavailable: vi.fn(),
      markCheckFailed: vi.fn(), handOff: vi.fn(() => null), isOpenInViewer: vi.fn(() => false), hasUnsavedChanges: vi.fn(() => false),
      expand: vi.fn(), exit: vi.fn(), stateRef: { current: state }
    };
    const html = renderToStaticMarkup(createElement(StandaloneDocumentView, {
      viewer: handle, mutationAvailable: true, requestConfirm: vi.fn(async () => true), setStatusText: vi.fn(), onExit: vi.fn(),
      onOpenAnotherFile: vi.fn(), onAddFolderToProjects: vi.fn(), initialStoredDrafts: { [UPPER_KEY]: null }
    })).replace(/&#x27;/g, "'");
    const edit = html.match(/<button[^>]*>(?:(?!<\/button>).)*Edit text(?:(?!<\/button>).)*<\/button>/)![0];
    expect(edit).toContain("disabled");
    expect(edit).toContain(VIEWER_EDIT_REASONS.caseTwin("notas.md"));
    // The same file without the other tab can be edited.
    expect(viewerEditReason({ mutationAvailable: true, resolved: true, listUnavailable: false, doc, caseTwin: null })).toBeNull();
    // That tab neither saves nor deletes the draft they may share, nor continues it.
    const autosave = slice(view, "const caseTwinHolds = caseTwin !== null;", "// Edit text continues a waiting draft");
    expect(autosave.indexOf("if (caseTwinHolds) return;")).toBeLessThan(autosave.indexOf("forgetStoredDraft(draftKey, draftPath)"));
    expect(slice(view, "// Edit text continues a waiting draft", "// Scroll to the section")).toContain("if (caseTwinHolds) return;");
  });
});

describe("(7) closing a tab never drops text typed while it was asked about", () => {
  /** A live Viewer state driven by the real reducer, read the way the view reads it after an await. */
  function live(actions: ViewerAction[]) {
    const ref = { current: run(actions) };
    return { ref, dispatch: (action: ViewerAction) => { ref.current = viewerReducer(ref.current, action); } };
  }
  const KEY = viewerPathKey("C:\\notes\\plan.md");
  const opened: ViewerAction[] = [{ type: "openFile", path: "C:\\notes\\plan.md", resolved: true, seq: 1 }, ...editing(KEY, "A\n", "A typed\n")];

  it("a plain close saves the draft once, asks once and closes (as before)", async () => {
    const viewer = live(opened);
    const persist = vi.fn(async () => true);
    const confirm = vi.fn(async () => true);
    const outcome = await runViewerCloseFlow({ currentDraft: () => viewer.ref.current.session?.drafts[KEY], persist, confirm });
    expect(outcome).toEqual({ close: true, text: "A typed\n", discardStored: false });
    expect(persist).toHaveBeenCalledTimes(1);
    expect(confirm).toHaveBeenCalledWith(true);
    // Keep editing: nothing closes. Not kept: Discard and close deletes the draft.
    expect(await runViewerCloseFlow({ currentDraft: () => viewer.ref.current.session?.drafts[KEY], persist, confirm: async () => false })).toEqual({ close: false });
    expect(await runViewerCloseFlow({ currentDraft: () => viewer.ref.current.session?.drafts[KEY], persist: async () => false, confirm })).toEqual({ close: true, text: "A typed\n", discardStored: true });
  });

  it("text typed while the question was open is saved again and asked about again", async () => {
    const viewer = live(opened);
    const saved: string[] = [];
    const answers = [deferred<boolean>(), deferred<boolean>()];
    let asked = 0;
    const flow = runViewerCloseFlow({
      currentDraft: () => viewer.ref.current.session?.drafts[KEY],
      persist: async (draft) => { saved.push(draft.text); return true; },
      confirm: () => answers[asked++].promise
    });
    await vi.waitFor(() => expect(asked).toBe(1));
    // B typed after A was saved as a draft, while "Close? Your changes are saved" is open.
    viewer.dispatch({ type: "draftChange", key: KEY, text: "A typed\nB\n" });
    answers[0].resolve(true);
    await vi.waitFor(() => expect(asked).toBe(2));
    expect(saved).toEqual(["A typed\n", "A typed\nB\n"]);
    answers[1].resolve(true);
    expect(await flow).toEqual({ close: true, text: "A typed\nB\n", discardStored: false });
  });

  it("holds the editor read-only for the whole close, and checks again before closing", () => {
    // The hold itself is tested by behaviour (viewer-editor-hold.test.ts); here, that the close uses it.
    const close = slice(view, "const closeTab", "const onSurfaceKeyDown");
    expect(close.indexOf("withViewerEditorHold(() => holdEditor(target.key), async () => {")).toBeGreaterThan(-1);
    expect(close.indexOf("withViewerEditorHold(() => holdEditor(target.key)")).toBeLessThan(close.indexOf("runViewerCloseFlow("));
    expect(close).toContain("currentDraft: () => liveDraft(target.key)");
    expect(view).toContain("const holdEditor = useCallback((key: string) => takeViewerHold(setHeldEditors, key), []);");
    expect(close.indexOf("VIEWER_COPY.closeKeptOpen(target.name)")).toBeLessThan(close.indexOf("resetDraftRead(target.key)"));
    expect(view).toContain("saving: saving || editorHeld");
    // A held editor is read-only: its textarea and actions are off.
    const html = renderToStaticMarkup(createElement(PreviewPane, {
      preview: { nodeId: -1, projectId: -1, path: "C:\\notes\\plan.md", displayPath: "C:\\notes\\plan.md", displayName: "plan.md", mode: "source", state: "ready", fileKind: "markdown", truncated: false, previewLimitBytes: 1024, wasRevealed: false, source: "A\n", renderedHtml: null, headings: [], links: [] },
      onReveal: vi.fn(), canReveal: false, onOpenProtectedSettings: vi.fn(), editing: true,
      editor: { available: true, draft: "A typed\n", baseline: "A\n", saving: true, dirty: true, canUndo: false, onChange: vi.fn(), onSave: vi.fn(async () => true), onRevert: vi.fn(), onUndo: vi.fn(), review: vi.fn() }
    }));
    expect(html).toMatch(/<textarea[^>]*disabled=""/);
  });
});

describe("(7) a put back never replaces text typed while it ran", () => {
  const KEY = viewerPathKey("C:\\notes\\plan.md");
  const opened: ViewerAction[] = [{ type: "openFile", path: "C:\\notes\\plan.md", resolved: true, seq: 1 }, ...editing(KEY, "A\n")];

  it("replaces the editor's text when nothing was typed (as before)", () => {
    const state = run(opened);
    const start = state.session!.drafts[KEY].text;
    expect(viewerPutBackKeepsTyping(start, state.session!.drafts[KEY])).toBe(false);
    expect(viewerPutBackKeepsTyping(undefined, undefined)).toBe(false);
    const after = viewerReducer(state, { type: "restored", key: KEY });
    expect(after.session!.drafts[KEY]).toBeUndefined();
    expect(after.session!.tabs[0]).toMatchObject({ doc: null, needsLoad: true });
  });

  it("keeps text typed after it began, still bound to the text it was typed over", () => {
    let state = run(opened);
    const start = state.session!.drafts[KEY].text;
    state = viewerReducer(state, { type: "draftChange", key: KEY, text: "A\nB\n" });
    expect(viewerPutBackKeepsTyping(start, state.session!.drafts[KEY])).toBe(true);
    state = viewerReducer(state, { type: "restored", key: KEY, keepDraft: true });
    expect(state.session!.drafts[KEY]).toMatchObject({ text: "A\nB\n", baselineHash: "h-A\n" });
    expect(state.session!.tabs[0]).toMatchObject({ doc: null, needsLoad: true });
    expect(viewerDirtyCount(state)).toBe(1);
    expect(VIEWER_COPY.typedDuringPutBack("plan.md")).toContain("your changes are kept here, unsaved");
  });

  it("every put back holds the editor from its question to its end and checks what was typed", () => {
    // The flow (hold before the first await, release on every path, typing kept)
    // is tested by behaviour in viewer-editor-hold.test.ts; here, that every put back uses it.
    for (const body of [slice(view, "const undoLastSave", "const discardDraft"), slice(view, "const putBackInterrupted", "const keepInterrupted")]) {
      expect(body).toContain("await runViewerPutBackFlow({");
      expect(body).toContain("hold: () => holdEditor(key),");
      expect(body).toContain("currentDraft: () => liveDraft(key),");
      expect(body.indexOf("hold: () => holdEditor(key)")).toBeLessThan(body.indexOf("requestConfirm("));
      expect(body).toContain("settle: (outcome) => settlePutBack(key, name, outcome,");
    }
    const settle = slice(view, "const settlePutBack", "const applyKeptOnRestored");
    expect(settle.indexOf("if (outcome.keptTyping) {")).toBeLessThan(settle.indexOf("dispatch({ type: \"restored\", key })"));
    // Kept text is bound to the hash of what the put back wrote.
    expect(settle).toContain("dispatch({ type: \"restored\", key, keepDraft: true, restoredHash: outcome.result.afterHash })");
    const list = slice(versions, "async function putBackWith", "async function removeVersion");
    expect(list).toContain("await runViewerPutBackFlow({");
    expect(list.indexOf("hold: () => onPutBackStart?.()")).toBeLessThan(list.indexOf("requestConfirm("));
    const wiring = slice(view, "onPutBackStart={() => {", "setStatusText={setStatusText}");
    expect(wiring.indexOf("putBackStartRef.current[tab.key] = liveDraft(tab.key)?.text")).toBeLessThan(wiring.indexOf("return holdEditor(tab.key)"));
    const kept = wiring.indexOf("keptTypingAfterPutBack(tab.key, tab.name, putBackStartRef.current[tab.key], result.afterHash)");
    expect(kept).toBeGreaterThan(-1);
    expect(kept).toBeLessThan(wiring.indexOf("dispatch({ type: \"restored\", key: tab.key })"));
  });
});
