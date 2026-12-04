// (1) One tab per file: the backend says which file a path opened (final path,
//     volume, file ID), so two spellings of one file merge into one tab, while
//     Notas.md and notas.md in a folder that tells case apart stay two. A stale
//     identity never turns the letter-case protection off.
// (2) Text kept after a put back gets a way forward: apply its edits on top of
//     the restored version (a three-way apply, bound to the hash the put back
//     wrote; refused on overlap) or discard it. Never on its own.
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { viewerIdentityKey, viewerPathKey } from "../standalone/standaloneRouting";
import { viewerCaseTwinEditing, viewerLinkShowsDocument } from "../standalone/viewerDocumentRules";
import {
  INITIAL_VIEWER_STATE,
  viewerCaseTwinKeys,
  viewerDirtyCount,
  viewerDraftDirty,
  viewerReducer,
  viewerTabFor,
  viewerTabMode,
  viewerUnkeptCount,
  type ViewerAction,
  type ViewerState
} from "../standalone/standaloneSession";
import type { StandaloneDocument, StandaloneFileIdentity } from "../standalone/standaloneTypes";
import type { StandaloneSessionHandle } from "../standalone/useStandaloneSession";
import { viewerStateAfterReopen, mirrorViewerState } from "../standalone/viewerRecoveryStore";
import type { FilePreview } from "../types";
import StandaloneDocumentView, { runViewerApplyKeptOnRestored, VIEWER_COPY } from "../views/StandaloneDocumentView";

const view = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8") as string;

const UPPER = "C:\\dev\\lx\\Notas.md";
const LOWER = "C:\\dev\\lx\\notas.md";
const SHOUTED = "C:\\DEV\\LX\\NOTAS.MD";
const UPPER_KEY = viewerPathKey(UPPER);
const LOWER_KEY = viewerPathKey(LOWER);
const SHOUTED_KEY = viewerPathKey(SHOUTED);

const ONE_FILE: StandaloneFileIdentity = { finalPath: "C:\\dev\\lx\\Notas.md", volumeSerial: "1A2B3C4D", fileId: "000000000000ABCD" };
const OTHER_FILE: StandaloneFileIdentity = { finalPath: "C:\\dev\\lx\\notas.md", volumeSerial: "1A2B3C4D", fileId: "000000000000ABCE" };
/** The same two files, read in a folder the backend said tells letter case apart. */
const CS_ONE: StandaloneFileIdentity = { ...ONE_FILE, caseSensitiveFolder: true };
const CS_OTHER: StandaloneFileIdentity = { ...OTHER_FILE, caseSensitiveFolder: true };

function run(actions: ViewerAction[], start: ViewerState = INITIAL_VIEWER_STATE): ViewerState {
  return actions.reduce(viewerReducer, start);
}

function doc(path: string, identity: StandaloneFileIdentity | null, source = "# N\n\n## Setup\n", hash = "h-1"): StandaloneDocument {
  const preview: FilePreview = {
    nodeId: -1, projectId: -1, path, displayPath: path, displayName: path.split("\\").at(-1)!, mode: "source", state: "ready", fileKind: "markdown",
    truncated: false, previewLimitBytes: 1_048_576, wasRevealed: false, source, renderedHtml: "<h1>N</h1>", headings: ["N"], links: [], sizeBytes: source.length
  };
  return { inputPath: path, folder: "C:\\dev\\lx", preview, contentHash: hash, facts: { encoding: "utf-8", sizeBytes: source.length }, editable: true, notEditableReason: null, interruptedSave: null, identity };
}

/** Open a path and let its document load, the way useStandaloneSession does. */
function openAndLoad(path: string, identity: StandaloneFileIdentity | null, seq: number, extra: Partial<Extract<ViewerAction, { type: "openFile" }>> = {}): ViewerAction[] {
  const key = viewerPathKey(path);
  return [
    { type: "openFile", path, resolved: false, seq, ...extra },
    { type: "docLoading", key, seq },
    { type: "docLoaded", key, seq, doc: doc(path, identity) }
  ];
}

describe("(1) one tab per file, from the backend's identity", () => {
  it("two spellings of one file merge into the tab already open", () => {
    let state = run([...openAndLoad(UPPER, ONE_FILE, 1, { mode: "source" }), { type: "markResolved", path: UPPER }]);
    expect(state.session!.tabs[0].identity).toBe(viewerIdentityKey(ONE_FILE));
    // Another spelling opened from a link, with a section to show.
    state = run(openAndLoad(SHOUTED, ONE_FILE, 2, { fragment: "setup" }), state);
    expect(state.session!.tabs.map((tab) => tab.key)).toEqual([UPPER_KEY]);
    expect(state.session!.activeKey).toBe(UPPER_KEY);
    expect(state.session!.tabs[0]).toMatchObject({ pendingFragment: "setup", resolved: true, mode: "rendered", needsLoad: true });
    // The place made for the other spelling's folder went with it.
    expect(state.session!.places.map((place) => place.key)).toEqual(["c:/dev/lx"]);
    expect(state.session!.aliases).toEqual({ [SHOUTED_KEY]: UPPER_KEY });
    // That spelling now reaches the one tab: opening it again adds nothing.
    expect(viewerTabFor(state.session, SHOUTED)?.key).toBe(UPPER_KEY);
    state = run([{ type: "openFile", path: SHOUTED, resolved: false, seq: 3, fragment: "top" }], state);
    expect(state.session!.tabs.map((tab) => tab.key)).toEqual([UPPER_KEY]);
    expect(state.session!.tabs[0].pendingFragment).toBe("top");
    expect(state.session!.places).toHaveLength(1);
    expect(viewerTabMode(state, SHOUTED)).toBe("rendered");
    // Closing the tab forgets the alias.
    state = viewerReducer(state, { type: "close", key: UPPER_KEY });
    expect(state.session).toBeNull();
  });

  it("a check that answers for the merged spelling reaches the one tab", () => {
    let state = run([...openAndLoad(UPPER, ONE_FILE, 1), ...openAndLoad(SHOUTED, ONE_FILE, 2)]);
    expect(state.session!.tabs).toHaveLength(1);
    state = viewerReducer(state, { type: "checkFailed", path: SHOUTED });
    expect(state.session!.tabs[0].checkFailed).toBe(true);
    state = viewerReducer(state, { type: "markResolved", path: SHOUTED });
    expect(state.session!.tabs[0]).toMatchObject({ resolved: true, checkFailed: false });
  });

  it("Notas.md and notas.md in a folder that tells case apart stay two tabs that never hold each other back", () => {
    let state = run([...openAndLoad(UPPER, CS_ONE, 1), ...openAndLoad(LOWER, CS_OTHER, 2)]);
    expect(state.session!.tabs.map((tab) => tab.key)).toEqual([UPPER_KEY, LOWER_KEY]);
    state = run([
      { type: "markResolved" },
      { type: "draftStart", key: LOWER_KEY, baseline: "l\n", baselineHash: "h-l" },
      { type: "draftChange", key: LOWER_KEY, text: "l typed\n" }
    ], state);
    // Two files once both are known: editing one leaves the other free.
    expect(viewerCaseTwinEditing(state.session, UPPER_KEY)).toBeNull();
    expect(viewerCaseTwinKeys(state.session, UPPER)).toEqual([UPPER_KEY]);
    expect(viewerCaseTwinKeys(state.session, LOWER)).toEqual([LOWER_KEY]);
  });

  it("keeps the letter-case rule only while an identity isn't known yet", () => {
    let state = run([...openAndLoad(UPPER, ONE_FILE, 1), { type: "openFile", path: LOWER, resolved: true, seq: 2 }]);
    state = run([
      { type: "draftStart", key: LOWER_KEY, baseline: "x\n", baselineHash: "h-x" },
      { type: "draftChange", key: LOWER_KEY, text: "x typed\n" }
    ], state);
    // notas.md hasn't loaded: it may be Notas.md, so only one may hold changes.
    expect(viewerCaseTwinEditing(state.session, UPPER_KEY)?.key).toBe(LOWER_KEY);
    expect(viewerCaseTwinKeys(state.session, UPPER)).toEqual([UPPER_KEY, LOWER_KEY]);
    // An older backend that sends no identity keeps the careful rule too.
    const older = run([...openAndLoad(UPPER, null, 1), ...openAndLoad(LOWER, null, 2)]);
    expect(older.session!.tabs).toHaveLength(2);
    expect(viewerCaseTwinKeys(older.session, UPPER)).toEqual([UPPER_KEY, LOWER_KEY]);
  });

  it("never folds a tab with unsaved text: the case-twin rule keeps the two apart instead", () => {
    let state = run([
      ...openAndLoad(UPPER, ONE_FILE, 1),
      { type: "openFile", path: SHOUTED, resolved: true, seq: 2 },
      { type: "draftStart", key: SHOUTED_KEY, baseline: "a\n", baselineHash: "h-a" },
      { type: "draftChange", key: SHOUTED_KEY, text: "a typed\n" },
      { type: "docLoading", key: SHOUTED_KEY, seq: 2 }
    ]);
    state = viewerReducer(state, { type: "docLoaded", key: SHOUTED_KEY, seq: 2, doc: doc(SHOUTED, ONE_FILE) });
    expect(state.session!.tabs.map((tab) => tab.key)).toEqual([UPPER_KEY, SHOUTED_KEY]);
    expect(state.session!.drafts[SHOUTED_KEY].text).toBe("a typed\n");
    // Same identity: one file, so one tab at a time holds changes.
    expect(viewerCaseTwinEditing(state.session, UPPER_KEY)?.key).toBe(SHOUTED_KEY);
  });

  it("a stale identity never turns the letter-case protection off (folder that doesn't tell case apart)", () => {
    // notas.md was read as one file; a tool then replaced it by a rename (a new
    // file ID), and NOTAS.MD reads the new one. The identities differ, but both
    // spellings share one kept draft here, so they stay maybe one file.
    const before: StandaloneFileIdentity = { finalPath: LOWER, volumeSerial: "1A2B3C4D", fileId: "0000000000000001", caseSensitiveFolder: false };
    const replaced: StandaloneFileIdentity = { finalPath: LOWER, volumeSerial: "1A2B3C4D", fileId: "0000000000000002", caseSensitiveFolder: false };
    let state = run([...openAndLoad(LOWER, before, 1), ...openAndLoad(SHOUTED, replaced, 2), { type: "markResolved" }]);
    expect(state.session!.tabs.map((tab) => tab.key)).toEqual([LOWER_KEY, SHOUTED_KEY]);
    state = run([
      { type: "draftStart", key: LOWER_KEY, baseline: "l\n", baselineHash: "h-l" },
      { type: "draftChange", key: LOWER_KEY, text: "l typed\n" }
    ], state);
    expect(viewerCaseTwinEditing(state.session, SHOUTED_KEY)?.key).toBe(LOWER_KEY);
    expect(viewerCaseTwinKeys(state.session, SHOUTED)).toEqual([LOWER_KEY, SHOUTED_KEY]);
    expect(viewerCaseTwinKeys(state.session, LOWER)).toEqual([LOWER_KEY, SHOUTED_KEY]);
    // Even with differing final paths: the folder doesn't tell case apart.
    const respelled = run([...openAndLoad(UPPER, ONE_FILE, 1), ...openAndLoad(LOWER, OTHER_FILE, 2)]);
    expect(viewerCaseTwinKeys(respelled.session, UPPER)).toEqual([UPPER_KEY, LOWER_KEY]);
  });

  it("two files only when both reads say the folder tells case apart and the final paths differ", () => {
    const twoFiles = run([...openAndLoad(UPPER, CS_ONE, 1), ...openAndLoad(LOWER, CS_OTHER, 2)]);
    expect(viewerCaseTwinKeys(twoFiles.session, UPPER)).toEqual([UPPER_KEY]);
    // Only one read says so: maybe one file.
    const oneSays = run([...openAndLoad(UPPER, CS_ONE, 1), ...openAndLoad(LOWER, OTHER_FILE, 2)]);
    expect(viewerCaseTwinKeys(oneSays.session, UPPER)).toEqual([UPPER_KEY, LOWER_KEY]);
    // Case-sensitive folder, same final path, new file ID (replaced since): maybe one file.
    const stale = run([...openAndLoad(UPPER, CS_ONE, 1), ...openAndLoad(SHOUTED, { ...CS_ONE, fileId: "000000000000FFFF" }, 2)]);
    expect(stale.session!.tabs).toHaveLength(2);
    expect(viewerCaseTwinKeys(stale.session, UPPER)).toEqual([UPPER_KEY, SHOUTED_KEY]);
  });

  it("every load replaces the tab's identity; a load that doesn't say leaves it unknown", () => {
    let state = run(openAndLoad(UPPER, CS_ONE, 1));
    expect(state.session!.tabs[0]).toMatchObject({ identity: viewerIdentityKey(CS_ONE), finalPath: CS_ONE.finalPath, caseSensitiveFolder: true });
    const replaced = { ...ONE_FILE, fileId: "0000000000000BBB", caseSensitiveFolder: false };
    state = run([{ type: "reload", key: UPPER_KEY }, { type: "docLoading", key: UPPER_KEY, seq: 2 }, { type: "docLoaded", key: UPPER_KEY, seq: 2, doc: doc(UPPER, replaced) }], state);
    expect(state.session!.tabs[0]).toMatchObject({ identity: viewerIdentityKey(replaced), caseSensitiveFolder: false });
    state = run([{ type: "reload", key: UPPER_KEY }, { type: "docLoading", key: UPPER_KEY, seq: 3 }, { type: "docLoaded", key: UPPER_KEY, seq: 3, doc: doc(UPPER, null) }], state);
    expect(state.session!.tabs[0]).toMatchObject({ identity: null, finalPath: null, caseSensitiveFolder: null });
  });

  it("a stale load (an older request) never merges", () => {
    let state = run([...openAndLoad(UPPER, ONE_FILE, 1), { type: "openFile", path: SHOUTED, resolved: false, seq: 2 }, { type: "docLoading", key: SHOUTED_KEY, seq: 5 }]);
    state = viewerReducer(state, { type: "docLoaded", key: SHOUTED_KEY, seq: 4, doc: doc(SHOUTED, ONE_FILE) });
    expect(state.session!.tabs).toHaveLength(2);
  });

  it("a link to the shown document spelled another way scrolls it instead of opening a tab", () => {
    const tab = { key: UPPER_KEY, identity: viewerIdentityKey(ONE_FILE) };
    expect(viewerLinkShowsDocument({ path: UPPER }, tab)).toBe(true);
    expect(viewerLinkShowsDocument({ path: SHOUTED, identity: ONE_FILE }, tab)).toBe(true);
    // Another file of the same name in a folder that tells case apart opens.
    expect(viewerLinkShowsDocument({ path: LOWER, identity: OTHER_FILE }, tab)).toBe(false);
    // Without an identity, letter case is never taken as the same file.
    expect(viewerLinkShowsDocument({ path: SHOUTED }, tab)).toBe(false);
    expect(viewerLinkShowsDocument({ path: SHOUTED, identity: ONE_FILE }, { key: UPPER_KEY })).toBe(false);
  });

  it("a Viewer mirrored before aliases existed still reopens", () => {
    const state = run(openAndLoad(UPPER, ONE_FILE, 1));
    expect("aliases" in state.session!).toBe(false);
    mirrorViewerState(state);
    const reopened = viewerStateAfterReopen();
    expect(viewerTabFor(reopened.session, SHOUTED)).toBeNull();
    expect(run(openAndLoad(SHOUTED, ONE_FILE, 2), reopened).session!.tabs).toHaveLength(1);
    mirrorViewerState(INITIAL_VIEWER_STATE);
  });
});

describe("(2) text kept after a put back: apply it on top, or discard", () => {
  const KEY = viewerPathKey("C:\\notes\\plan.md");
  function kept(restored: { restoredHash?: string | null } = {}): { ref: { current: ViewerState }; dispatch: (action: ViewerAction) => void } {
    const ref = { current: run([
      { type: "openFile", path: "C:\\notes\\plan.md", resolved: true, seq: 1 },
      { type: "editOn", key: KEY },
      { type: "setMode", key: KEY, mode: "edit" },
      // The text before the put back; the person typed a line at the end while it ran.
      { type: "draftStart", key: KEY, baseline: BEFORE, baselineHash: "h-before" },
      { type: "draftChange", key: KEY, text: TYPED },
      { type: "restored", key: KEY, keepDraft: true, restoredHash: "h-restored", ...restored }
    ]) };
    return { ref, dispatch: (action) => { ref.current = viewerReducer(ref.current, action); } };
  }
  const BEFORE = "one\ntwo\nthree\nfour\nfive\n";
  const TYPED = "one\ntwo\nthree\nfour\nfive\nsix\n";
  /** What the put back wrote: its first line differs from the text the person typed over. */
  const RESTORED = "ONE\ntwo\nthree\nfour\nfive\n";
  const PATH = "C:\\notes\\plan.md";
  const apply = (viewer: ReturnType<typeof kept>, readFile: () => Promise<StandaloneDocument>) =>
    runViewerApplyKeptOnRestored({ key: KEY, currentDraft: () => viewer.ref.current.session?.drafts[KEY], readFile, dispatch: viewer.dispatch });

  it("keeps the text bound to the text it was typed over and to what the put back wrote, marked for the person's choice", () => {
    const viewer = kept();
    expect(viewer.ref.current.session!.drafts[KEY]).toEqual({ baseline: BEFORE, baselineHash: "h-before", text: TYPED, afterPutBack: true, restoredHash: "h-restored" });
    // Typing on keeps the mark.
    viewer.dispatch({ type: "draftChange", key: KEY, text: `${TYPED}seven\n` });
    expect(viewer.ref.current.session!.drafts[KEY].afterPutBack).toBe(true);
    // Never applied on its own: a rebase without the mark does nothing.
    const plain = run([{ type: "openFile", path: PATH, resolved: true, seq: 1 }, { type: "draftStart", key: KEY, baseline: "A\n", baselineHash: "h-A" }]);
    expect(viewerReducer(plain, { type: "draftRebase", key: KEY, baseline: "Z\n", baselineHash: "h-Z", text: "Z\n", fromText: "A\n" })).toBe(plain);
    // Nor onto text other than the text the edits were taken from.
    const now = viewer.ref.current;
    expect(viewerReducer(now, { type: "draftRebase", key: KEY, baseline: RESTORED, baselineHash: "h-restored", text: "x", fromText: TYPED })).toBe(now);
  });

  it("Apply makes the person's edits in the restored text (non-overlapping), keeping what was typed while it read", async () => {
    const viewer = kept();
    let release!: (value: StandaloneDocument) => void;
    const reading = new Promise<StandaloneDocument>((done) => { release = done; });
    const applying = apply(viewer, () => reading);
    viewer.dispatch({ type: "draftChange", key: KEY, text: "one\ntwo\nthree, edited\nfour\nfive\nsix\n" });
    release(doc(PATH, null, RESTORED, "h-restored"));
    expect(await applying).toEqual({ status: "applied" });
    const draft = viewer.ref.current.session!.drafts[KEY];
    // The put back's first line stays; the person's two edits are made on top of it.
    expect(draft).toEqual({ baseline: RESTORED, baselineHash: "h-restored", text: "ONE\ntwo\nthree, edited\nfour\nfive\nsix\n" });
    expect(viewerDraftDirty(draft)).toBe(true);
    // Save now works as usual, bound to the restored hash.
    viewer.dispatch({ type: "saved", key: KEY, content: draft.text, afterHash: "h-saved", oldCopyHash: "h-restored" });
    expect(viewer.ref.current.session!.drafts[KEY]).toEqual({ baseline: draft.text, baselineHash: "h-saved", text: draft.text });
  });

  it("an edit overlapping the put back's change is refused: the kept text stays, and only copy or discard is offered", async () => {
    const viewer = kept();
    viewer.dispatch({ type: "draftChange", key: KEY, text: "uno\ntwo\nthree\nfour\nfive\nsix\n" });
    const before = viewer.ref.current.session!.drafts[KEY];
    expect(await apply(viewer, async () => doc(PATH, null, RESTORED, "h-restored"))).toEqual({ status: "conflict", where: "line 1" });
    const draft = viewer.ref.current.session!.drafts[KEY];
    expect(draft).toEqual({ ...before, putBackConflict: "line 1" });
    expect(draft.text).toBe("uno\ntwo\nthree\nfour\nfive\nsix\n");
    // Asking again applies nothing, and a rebase is refused while the conflict stands.
    const read = vi.fn(async () => doc(PATH, null, RESTORED, "h-restored"));
    expect(await apply(viewer, read)).toEqual({ status: "nothing" });
    expect(read).not.toHaveBeenCalled();
    const now = viewer.ref.current;
    expect(viewerReducer(now, { type: "draftRebase", key: KEY, baseline: RESTORED, baselineHash: "h-restored", text: RESTORED, fromText: draft.text })).toBe(now);
    expect(VIEWER_COPY.keptAfterPutBackConflict("plan.md", "line 1")).toContain("Copy what you need, then Discard changes.");
  });

  it("the file changed on disk after the put back: refused, nothing applied", async () => {
    const viewer = kept();
    const before = viewer.ref.current;
    expect(await apply(viewer, async () => doc(PATH, null, `${RESTORED}added by a tool\n`, "h-later"))).toEqual({ status: "changed" });
    expect(viewer.ref.current).toBe(before);
    // Without the hash of what the put back wrote, there is nothing to bind to.
    const unbound = kept({ restoredHash: null });
    const read = vi.fn(async () => doc(PATH, null, RESTORED, "h-restored"));
    expect(await apply(unbound, read)).toEqual({ status: "changed" });
    expect(read).not.toHaveBeenCalled();
  });

  it("a kept draft with no edits in it applies nothing", async () => {
    const viewer = kept();
    viewer.dispatch({ type: "draftChange", key: KEY, text: BEFORE });
    const before = viewer.ref.current;
    const read = vi.fn(async () => doc(PATH, null, RESTORED, "h-restored"));
    expect(await apply(viewer, read)).toEqual({ status: "nothing" });
    expect(read).not.toHaveBeenCalled();
    expect(viewer.ref.current).toBe(before);
  });

  it("Apply does nothing when the file can't be read exactly, or the text was discarded meanwhile", async () => {
    const viewer = kept();
    const before = viewer.ref.current;
    const unreadable = { ...doc(PATH, null), contentHash: null };
    expect(await apply(viewer, async () => unreadable)).toEqual({ status: "unreadable" });
    expect(viewer.ref.current).toBe(before);
    const discarded = await apply(viewer, async () => { viewer.dispatch({ type: "draftDiscard", key: KEY }); return doc(PATH, null, RESTORED, "h-restored"); });
    expect(discarded).toEqual({ status: "nothing" });
    expect(viewer.ref.current.session!.drafts[KEY]).toBeUndefined();
  });

  it("the notice offers both choices, and Review refuses until one is made", () => {
    const viewer = kept();
    viewer.dispatch({ type: "docLoading", key: KEY, seq: 2 });
    viewer.dispatch({ type: "docLoaded", key: KEY, seq: 2, doc: doc("C:\\notes\\plan.md", null, RESTORED, "h-restored") });
    const html = renderNotice(viewer.ref.current);
    expect(html).toContain(VIEWER_COPY.keptAfterPutBack("plan.md"));
    expect(html).toContain(`>${VIEWER_COPY.keptAfterPutBackApply}</button>`);
    expect(html).toMatch(/viewer-kept-after-put-back[\s\S]*>Discard changes<\/button>/);
    expect(VIEWER_COPY.typedDuringPutBack("plan.md")).toContain("Apply my changes on top of the restored version, or Discard changes");
    expect(VIEWER_COPY.keptAfterPutBackSaveBlocked).toContain("Nothing was changed.");
    // Review (the only way to Save) refuses until a choice is made.
    const review = view.slice(view.indexOf("review: (text: string) => {"), view.indexOf("pendingReason: editReason"));
    expect(review.indexOf("if (draft.afterPutBack) return Promise.reject(new Error(VIEWER_COPY.keptAfterPutBackSaveBlocked));")).toBeGreaterThan(-1);
    expect(review.indexOf("draft.afterPutBack")).toBeLessThan(review.indexOf("api.review("));
    // After a conflict: only copying or discarding, and which lines conflict.
    viewer.dispatch({ type: "draftChange", key: KEY, text: "uno\ntwo\nthree\nfour\nfive\nsix\n" });
    viewer.dispatch({ type: "draftPutBackConflict", key: KEY, where: "line 1", fromText: "uno\ntwo\nthree\nfour\nfive\nsix\n" });
    const refused = renderNotice(viewer.ref.current);
    expect(refused).toContain(VIEWER_COPY.keptAfterPutBackConflict("plan.md", "line 1"));
    expect(refused).toContain(`>${VIEWER_COPY.keptAfterPutBackCopy}</button>`);
    expect(refused).toMatch(/viewer-kept-after-put-back[\s\S]*>Discard changes<\/button>/);
    expect(refused).not.toContain(`>${VIEWER_COPY.keptAfterPutBackApply}</button>`);
  });

  function renderNotice(state: ViewerState): string {
    const handle: StandaloneSessionHandle = {
      session: state.session, dirtyCount: viewerDirtyCount(state), unkeptCount: viewerUnkeptCount(state), dispatch: vi.fn(),
      openFromWindows: vi.fn(), openFolderFromWindows: vi.fn(), openFile: vi.fn(), markResolved: vi.fn(), markListUnavailable: vi.fn(),
      markCheckFailed: vi.fn(), handOff: vi.fn(() => null), isOpenInViewer: vi.fn(() => false), hasUnsavedChanges: vi.fn(() => false),
      expand: vi.fn(), exit: vi.fn(), stateRef: { current: state }
    };
    const html = renderToStaticMarkup(createElement(StandaloneDocumentView, {
      viewer: handle, mutationAvailable: true, requestConfirm: vi.fn(async () => true), setStatusText: vi.fn(), onExit: vi.fn(),
      onOpenAnotherFile: vi.fn(), onAddFolderToProjects: vi.fn(), initialStoredDrafts: { [KEY]: null }
    })).replace(/&#x27;/g, "'");
    return html;
  }
});
