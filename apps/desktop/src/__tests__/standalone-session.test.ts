import { describe, expect, it } from "vitest";

import {
  INITIAL_VIEWER_STATE,
  listingKey,
  viewerActivePlace,
  viewerActiveTab,
  viewerDirtyCount,
  viewerUnkeptCount,
  viewerHasUnsavedChanges,
  viewerReducer,
  viewerTabMode,
  viewerTabNeedsLoad,
  type ViewerAction,
  type ViewerState
} from "../standalone/standaloneSession";
import { runViewerPathCheck, viewerInnerOpenAction, type ViewerPathCheckResult } from "../standalone/useStandaloneSession";
import { viewerUndoAvailable } from "../standalone/viewerDocumentRules";
import type { StandaloneDocument } from "../standalone/standaloneTypes";
import type { FilePreview } from "../types";

function run(actions: ViewerAction[], start: ViewerState = INITIAL_VIEWER_STATE): ViewerState {
  return actions.reduce(viewerReducer, start);
}

function preview(path: string, mode: "rendered" | "source" = "rendered", source = "# Notes\n"): FilePreview {
  return {
    nodeId: -1, projectId: -1, path, displayPath: path, displayName: path.split("\\").at(-1)!, mode,
    state: "ready", fileKind: "markdown", truncated: false, previewLimitBytes: 1024, wasRevealed: false,
    source, renderedHtml: "<h1>Notes</h1>", headings: [], links: []
  };
}

function doc(path: string, mode: "rendered" | "source" = "source"): StandaloneDocument {
  return { inputPath: path, folder: "C:\\notes", preview: preview(path, mode), contentHash: mode === "source" ? "hash-1" : null, editable: true };
}

describe("Viewer session reducer", () => {
  it("keeps Source on a normal return but opens a linked section in Rendered", () => {
    const path = "C:\\notes\\guide.md";
    const key = "c:/notes/guide.md";
    const state = run([
      { type: "openFile", path, resolved: true, mode: "source" },
      { type: "docLoading", key, seq: 1 },
      { type: "docLoaded", key, seq: 1, doc: doc(path, "source") },
      { type: "openFile", path: "C:\\notes\\README.md", resolved: true }
    ]);
    const ordinaryReturn = viewerReducer(state, { type: "activate", key });
    expect(viewerActiveTab(ordinaryReturn.session)).toMatchObject({ mode: "source", needsLoad: false, pendingFragment: null });
    const pathLink = viewerReducer(state, viewerInnerOpenAction(path, null, undefined, null));
    expect(viewerActiveTab(pathLink.session)).toMatchObject({ mode: "source", needsLoad: false });
    for (const fragment of ["details", ""]) {
      const section = viewerReducer(state, viewerInnerOpenAction(path, null, undefined, fragment));
      expect(viewerActiveTab(section.session)).toMatchObject({ mode: "rendered", needsLoad: true, pendingFragment: fragment });
      expect(section.session!.tabs).toHaveLength(2);
    }
  });

  it("keeps an active editor and its unsaved text when a link targets that tab", () => {
    const path = "C:\\notes\\guide.md";
    const key = "c:/notes/guide.md";
    const state = run([
      { type: "openFile", path, resolved: true, mode: "edit" },
      { type: "draftStart", key, baseline: "old", baselineHash: "base" },
      { type: "draftChange", key, text: "unsaved" },
      { type: "openFile", path: "C:\\notes\\README.md", resolved: true }
    ]);
    const linked = viewerReducer(state, viewerInnerOpenAction(path, null, undefined, "details"));
    expect(viewerActiveTab(linked.session)).toMatchObject({ mode: "edit", pendingFragment: "details" });
    expect(linked.session!.drafts[key]).toBe(state.session!.drafts[key]);
    expect(linked.session!.drafts[key].text).toBe("unsaved");
  });

  it("opens a file from Windows as the first document of a new session, in its own folder", () => {
    const state = run([{ type: "openFile", path: "C:\\notes\\todo.md", resolved: false, seq: 1 }]);
    const tab = viewerActiveTab(state.session)!;
    expect(tab.path).toBe("C:\\notes\\todo.md");
    expect(tab.name).toBe("todo.md");
    expect(tab.resolved).toBe(false);
    expect(viewerActivePlace(state.session)).toMatchObject({ root: "C:\\notes", kind: "file" });
    expect(viewerTabNeedsLoad(tab)).toBe(true);
  });

  it("never drops a document of a batch and gives focus to the latest request only", () => {
    const state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: false, seq: 1 },
      { type: "openFile", path: "C:\\b\\two.md", resolved: false, seq: 2 },
      { type: "openFile", path: "C:\\c\\three.md", resolved: false, seq: 3 },
      // A late answer for an older request opens in the background.
      { type: "openFile", path: "C:\\a\\four.md", resolved: true, seq: 2 }
    ]);
    expect(state.session!.tabs.map((tab) => tab.name)).toEqual(["one.md", "two.md", "three.md", "four.md"]);
    expect(viewerActiveTab(state.session)!.name).toBe("three.md");
    expect(state.session!.places.map((place) => place.root)).toEqual(["C:\\a", "C:\\b", "C:\\c"]);
  });

  it("opens the same path once, whatever its separators, \\\\?\\ prefix or drive letter case", () => {
    const state = run([
      { type: "openFile", path: "C:\\Notes\\Todo.md", resolved: false, seq: 1 },
      { type: "openFile", path: "c:/Notes/Todo.md", resolved: true, seq: 2 },
      { type: "openFile", path: "\\\\?\\C:\\Notes\\Todo.md", resolved: true, seq: 3 }
    ]);
    expect(state.session!.tabs).toHaveLength(1);
    expect(state.session!.tabs[0].resolved).toBe(true);
  });

  it("activates and closes tabs, and closes itself when nothing is left to show", () => {
    let state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: true, seq: 1 },
      { type: "openFile", path: "C:\\a\\two.md", resolved: true, seq: 2 }
    ]);
    state = viewerReducer(state, { type: "activate", key: "c:/a/one.md" });
    expect(viewerActiveTab(state.session)!.name).toBe("one.md");
    state = viewerReducer(state, { type: "close", key: "c:/a/one.md" });
    expect(viewerActiveTab(state.session)!.name).toBe("two.md");
    state = viewerReducer(state, { type: "close", key: "c:/a/two.md" });
    expect(state.session).toBeNull();
  });

  it("keeps a folder open after its last file closes", () => {
    let state = run([
      { type: "openFolder", root: "D:\\docs", seq: 1 },
      { type: "openFile", path: "D:\\docs\\README.md", placeRoot: "D:\\docs", placeKind: "folder", resolved: true }
    ]);
    expect(viewerActivePlace(state.session)).toMatchObject({ kind: "folder", root: "D:\\docs" });
    expect(viewerActiveTab(state.session)!.placeKey).toBe("d:/docs");
    state = viewerReducer(state, { type: "close", key: "d:/docs/README.md" });
    expect(state.session).not.toBeNull();
    expect(viewerActiveTab(state.session)).toBeNull();
  });

  it("hands a file over to its project: its tab closes and the mode it showed is returned", () => {
    let state = run([
      { type: "openFile", path: "C:\\proj\\README.md", resolved: false, seq: 1, mode: "rendered" },
      { type: "setMode", key: "c:/proj/README.md", mode: "source" }
    ]);
    // A path that may be the same file (letter case aside) is handed off too.
    expect(viewerTabMode(state, "C:\\PROJ\\readme.md")).toBe("source");
    state = viewerReducer(state, { type: "handOff", path: "C:\\proj\\README.md" });
    expect(state.session).toBeNull();
    expect(viewerTabMode(state, "C:\\proj\\README.md")).toBeNull();
  });

  it("marks one path or every path as checked against your projects", () => {
    let state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: false, seq: 1 },
      { type: "openFile", path: "C:\\a\\two.md", resolved: false, seq: 2 }
    ]);
    // Marking a file as outside your projects (which turns editing on) needs its exact path.
    state = viewerReducer(state, { type: "markResolved", path: "c:/a/ONE.md" });
    expect(state.session!.tabs.map((tab) => tab.resolved)).toEqual([false, false]);
    state = viewerReducer(state, { type: "markResolved", path: "c:/a/one.md" });
    expect(state.session!.tabs.map((tab) => tab.resolved)).toEqual([true, false]);
    state = viewerReducer(state, { type: "markResolved" });
    expect(state.session!.tabs.every((tab) => tab.resolved)).toBe(true);
    state = viewerReducer(state, { type: "listUnavailable" });
    expect(state.session!.listUnavailable).toBe(true);
  });

  it("ignores a stale document answer and reloads after a mode change between Rendered and Source", () => {
    const key = "c:/a/one.md";
    let state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: true, seq: 1 },
      { type: "docLoading", key, seq: 1 },
      { type: "docLoading", key, seq: 2 },
      { type: "docLoaded", key, seq: 1, doc: doc("C:\\a\\one.md", "rendered") }
    ]);
    expect(viewerActiveTab(state.session)!.doc).toBeNull();
    state = viewerReducer(state, { type: "docLoaded", key, seq: 2, doc: doc("C:\\a\\one.md", "rendered") });
    expect(viewerActiveTab(state.session)!.doc).not.toBeNull();
    expect(viewerTabNeedsLoad(viewerActiveTab(state.session)!)).toBe(false);
    state = viewerReducer(state, { type: "setMode", key, mode: "source" });
    expect(viewerTabNeedsLoad(viewerActiveTab(state.session)!)).toBe(true);
    state = run([{ type: "docLoading", key, seq: 3 }, { type: "docLoaded", key, seq: 3, doc: doc("C:\\a\\one.md", "source") }], state);
    // Edit text reads Source too, so switching Source → Edit needs no new read.
    state = viewerReducer(state, { type: "setMode", key, mode: "edit" });
    expect(viewerTabNeedsLoad(viewerActiveTab(state.session)!)).toBe(false);
  });

  it("keeps drafts per path, counts only unsaved ones, and rebases after a save", () => {
    const key = "c:/a/one.md";
    let state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: true, seq: 1 },
      { type: "openFile", path: "C:\\a\\two.md", resolved: true, seq: 2 },
      { type: "editOn", key },
      { type: "draftStart", key, baseline: "old", baselineHash: "h-old" },
      { type: "draftStart", key: "c:/a/two.md", baseline: "same", baselineHash: "h-2" }
    ]);
    expect(viewerDirtyCount(state)).toBe(0);
    state = viewerReducer(state, { type: "draftChange", key, text: "new" });
    expect(viewerDirtyCount(state)).toBe(1);
    // A second draftStart never replaces the baseline of a draft in progress.
    state = viewerReducer(state, { type: "draftStart", key, baseline: "other", baselineHash: "h-other" });
    expect(state.session!.drafts[key]).toEqual({ baseline: "old", baselineHash: "h-old", text: "new" });
    state = viewerReducer(state, { type: "saved", key, content: "new", afterHash: "h-new", oldCopyHash: "h-old", oldCopyName: "one.old.md" });
    expect(viewerDirtyCount(state)).toBe(0);
    expect(state.session!.drafts[key]).toEqual({ baseline: "new", baselineHash: "h-new", text: "new" });
    // Undo binds to the old copy next to the file and to the file as saved.
    expect(state.session!.lastSaved[key]).toEqual({ afterHash: "h-new", oldCopyHash: "h-old", oldCopyName: "one.old.md" });
    expect(state.session!.tabs[0].needsLoad).toBe(true);
    state = viewerReducer(state, { type: "restored", key });
    expect(state.session!.lastSaved[key]).toBeUndefined();
    expect(state.session!.drafts[key]).toBeUndefined();
  });

  it("keeps a CRLF file's line endings and its BOM when the editor hands back LF text", () => {
    const key = "c:/a/one.md";
    const baseline = "\uFEFF# Title\r\n\r\nOld\r\n";
    let state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: true, seq: 1 },
      { type: "draftStart", key, baseline, baselineHash: "h" }
    ]);
    state = viewerReducer(state, { type: "draftChange", key, text: "# Title\n\nNew\n" });
    expect(state.session!.drafts[key].text).toBe("\uFEFF# Title\r\n\r\nNew\r\n");
    // Typing back the exact original text is not a change.
    state = viewerReducer(state, { type: "draftChange", key, text: "# Title\n\nOld\n" });
    expect(viewerDirtyCount(state)).toBe(0);
  });

  it("forgets the shown document after Undo / Put back, so the editor can't start from the replaced text", () => {
    const key = "c:/a/one.md";
    let state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: true, seq: 1 },
      { type: "docLoading", key, seq: 5 },
      { type: "docLoaded", key, seq: 5, doc: doc("C:\\a\\one.md") },
      { type: "draftStart", key, baseline: "# Notes\n", baselineHash: "hash-1" },
      { type: "draftChange", key, text: "# Saved\n" },
      { type: "saved", key, content: "# Saved\n", afterHash: "h-saved", oldCopyHash: "hash-1", oldCopyName: "one.old.md" }
    ]);
    expect(viewerActiveTab(state.session)!.doc).not.toBeNull();
    state = viewerReducer(state, { type: "restored", key });
    const tab = viewerActiveTab(state.session)!;
    expect(tab.doc).toBeNull();
    expect(tab.firstFrame).toBeNull();
    expect(viewerTabNeedsLoad(tab)).toBe(true);
    // A load that was already under way before the restore can't bring the old text back.
    state = viewerReducer(state, { type: "docLoaded", key, seq: 4, doc: doc("C:\\a\\one.md") });
    expect(viewerActiveTab(state.session)!.doc).toBeNull();
  });

  it("discards a draft and forgets drafts of a closed tab", () => {
    const key = "c:/a/one.md";
    let state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: true, seq: 1 },
      { type: "openFile", path: "C:\\a\\two.md", resolved: true, seq: 2 },
      { type: "draftStart", key, baseline: "a", baselineHash: "h" },
      { type: "draftChange", key, text: "b" }
    ]);
    expect(viewerDirtyCount(state)).toBe(1);
    state = viewerReducer(state, { type: "draftDiscard", key });
    expect(viewerDirtyCount(state)).toBe(0);
    state = run([{ type: "draftStart", key, baseline: "a", baselineHash: "h" }, { type: "draftChange", key, text: "c" }, { type: "close", key }], state);
    expect(viewerDirtyCount(state)).toBe(0);
  });

  it("doesn't count changes already kept as a draft among those closing would lose", () => {
    const key = "c:/a/one.md";
    let state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: true, seq: 1 },
      { type: "draftStart", key, baseline: "a", baselineHash: "h" },
      { type: "draftChange", key, text: "b" }
    ]);
    expect(viewerDirtyCount(state)).toBe(1);
    expect(viewerUnkeptCount(state)).toBe(1);
    // The soft save of "b" finished: closing loses nothing.
    state = viewerReducer(state, { type: "draftKept", key, text: "b" });
    expect(viewerDirtyCount(state)).toBe(1);
    expect(viewerUnkeptCount(state)).toBe(0);
    // Typing again before the next soft save: that text isn't kept yet.
    state = viewerReducer(state, { type: "draftChange", key, text: "bc" });
    expect(viewerUnkeptCount(state)).toBe(1);
    // A late report for an older text doesn't cover the newer one.
    state = viewerReducer(state, { type: "draftKept", key, text: "b" });
    expect(viewerUnkeptCount(state)).toBe(1);
    state = viewerReducer(state, { type: "draftKept", key, text: "bc" });
    expect(viewerUnkeptCount(state)).toBe(0);
    // A kept report for a file without a draft changes nothing.
    expect(viewerReducer(state, { type: "draftKept", key: "c:/a/none.md", text: "x" })).toBe(state);
  });

  it("caches listings per folder and toggles expanded folders", () => {
    let state = run([{ type: "openFolder", root: "D:\\docs", seq: 1 }]);
    state = viewerReducer(state, { type: "listingLoading", placeKey: "d:/docs", relativePath: "" });
    expect(state.session!.listings[listingKey("d:/docs", "")].status).toBe("loading");
    state = viewerReducer(state, { type: "listingLoaded", placeKey: "d:/docs", relativePath: "", listing: { root: "D:\\docs", entries: [], hiddenCount: 2, truncated: false } });
    expect(state.session!.listings[listingKey("d:/docs", "")].listing?.hiddenCount).toBe(2);
    state = viewerReducer(state, { type: "toggleExpanded", placeKey: "d:/docs", relativePath: "guides" });
    expect(state.session!.expanded[listingKey("d:/docs", "guides")]).toBe(true);
    state = viewerReducer(state, { type: "toggleExpanded", placeKey: "d:/docs", relativePath: "guides" });
    expect(state.session!.expanded[listingKey("d:/docs", "guides")]).toBeUndefined();
  });

  it("closes completely on exit", () => {
    const state = run([{ type: "openFile", path: "C:\\a\\one.md", resolved: true, seq: 1 }, { type: "exit" }]);
    expect(state.session).toBeNull();
  });
});

describe("Viewer files reached from inside Viewer", () => {
  const dirtyDraft: ViewerAction[] = [
    { type: "editOn", key: "c:/Code/notes.md" },
    { type: "draftStart", key: "c:/Code/notes.md", baseline: "# Notes\n", baselineHash: "hash-1" },
    { type: "draftChange", key: "c:/Code/notes.md", text: "# Notes\nTyped\n" }
  ];

  it("a folder row, a followed link and a starting file open unchecked (adversarial #1)", () => {
    const action = viewerInnerOpenAction("C:\\Code\\ProjA\\README.md", "C:\\Code", "folder", "intro");
    expect(action).toMatchObject({ type: "openFile", resolved: false, fragment: "intro" });
    const state = run([{ type: "openFolder", root: "C:\\Code", seq: 1 }, action]);
    expect(viewerActiveTab(state.session)!.resolved).toBe(false);
  });

  it("a file in one of your projects stays read-only, even if a later answer says otherwise (adversarial #1)", async () => {
    let state = run([{ type: "openFolder", root: "C:\\Code", seq: 1 }, viewerInnerOpenAction("C:\\Code\\ProjA\\README.md", "C:\\Code", "folder", null)]);
    const dispatch = (action: ViewerAction) => { state = viewerReducer(state, action); };
    const result = await runViewerPathCheck("C:\\Code\\ProjA\\README.md", async () => ({ status: "inProject", projectRoot: "C:\\Code\\ProjA" }), dispatch);
    expect(result.status).toBe("inProject");
    let tab = viewerActiveTab(state.session)!;
    expect(tab.projectRoot).toBe("C:\\Code\\ProjA");
    expect(tab.resolved).toBe(false);
    dispatch({ type: "markResolved" });
    tab = viewerActiveTab(state.session)!;
    expect(tab.resolved).toBe(false);
  });

  it("a file confirmed outside your projects becomes editable; a failed check keeps editing off", async () => {
    let state = run([
      { type: "openFolder", root: "C:\\Code", seq: 1 },
      viewerInnerOpenAction("C:\\Code\\notes.md", "C:\\Code", "folder", null),
      viewerInnerOpenAction("C:\\Code\\other.md", "C:\\Code", "folder", null)
    ]);
    const dispatch = (action: ViewerAction) => { state = viewerReducer(state, action); };
    await runViewerPathCheck("C:\\Code\\notes.md", async () => ({ status: "outside" }), dispatch);
    await runViewerPathCheck("C:\\Code\\other.md", async () => { throw new Error("list closed"); }, dispatch);
    const [notes, other] = state.session!.tabs;
    expect(notes.resolved).toBe(true);
    expect(other).toMatchObject({ resolved: false, checkFailed: true });
    // Without a check at all, nothing is taken as outside your projects.
    const none: ViewerPathCheckResult = await runViewerPathCheck("C:\\Code\\notes.md", undefined, () => undefined);
    expect(none.status).toBe("unavailable");
  });

  it("a failed check never takes editing from a file already confirmed (adversarial #8)", () => {
    let state = run([{ type: "openFile", path: "C:\\a\\one.md", resolved: false, seq: 1 }, { type: "checkFailed", path: "C:\\a\\one.md" }]);
    expect(viewerActiveTab(state.session)!.checkFailed).toBe(true);
    state = run([{ type: "openFile", path: "C:\\a\\two.md", resolved: true, seq: 1 }, { type: "checkFailed", path: "C:\\a\\two.md" }]);
    expect(viewerActiveTab(state.session)!.checkFailed).toBe(false);
  });

  it("a hand-off never drops unsaved changes unless the person discards them (adversarial #3, #7)", () => {
    let state = run([{ type: "openFile", path: "C:\\Code\\notes.md", resolved: true, seq: 1 }, ...dirtyDraft]);
    expect(viewerHasUnsavedChanges(state, "c:/CODE/notes.md")).toBe(true);
    state = viewerReducer(state, { type: "handOff", path: "C:\\Code\\notes.md" });
    expect(state.session!.drafts["c:/Code/notes.md"].text).toBe("# Notes\nTyped\n");
    state = viewerReducer(state, { type: "handOff", path: "C:\\Code\\notes.md", discardChanges: true });
    expect(state.session).toBeNull();
  });

  it("Undo last change waits until nothing is unsaved (adversarial #2)", () => {
    const saved = { afterHash: "h", oldCopyHash: "h-old", oldCopyName: "a.old.md" };
    expect(viewerUndoAvailable(saved, { baseline: "a", baselineHash: "h", text: "a" })).toBe(true);
    expect(viewerUndoAvailable(saved, { baseline: "a", baselineHash: "h", text: "a typed" })).toBe(false);
    expect(viewerUndoAvailable(undefined, undefined)).toBe(false);
  });
});
