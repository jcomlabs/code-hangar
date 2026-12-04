// Viewer two-level saving : drafts (soft saves)
// in Code Hangar's data folder while typing, and a real save that keeps the
// text from before as an old copy name.old.md (in Code Hangar's old copies
// folder by default, 25 Sep 2026). Plus old 8-bit (code page)
// and UTF-16 files being editable, and the one-time startup tidy-up notice.
import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { viewerReducer, INITIAL_VIEWER_STATE, type ViewerAction } from "../standalone/standaloneSession";
import { viewerCaseTwinEditing, viewerDraftStep } from "../standalone/viewerDocumentRules";
import { encodingEditReason, encodingReadingNotice, isCodePageEncoding, textEncodingEditable } from "../standalone/textEncoding";
import { codePageLabel, viewerEncodingEditNote, viewerEncodingEditReason } from "../standalone/viewerEncoding";
import { oldCopyExample, VIEWER_COPY, VIEWER_DRAFT_DELAY_MS } from "../views/StandaloneDocumentView";

const view = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8") as string;
const api = readFileSync(new URL("../standalone/standaloneEditApi.ts", import.meta.url), "utf8") as string;
const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

describe("drafts (soft saves)", () => {
  const draftKey = "c:/fixture/notes/one.md";
  const draftText = "latest typing";
  const openSecond: ViewerAction = { type: "openFile", path: "C:\\fixture\\notes\\two.md", resolved: true };
  it.each<{ name: string; moves: ViewerAction[]; elapsed?: number; expectedSaves: number }>([
    { name: "opening a new tab", moves: [openSecond], expectedSaves: 1 },
    { name: "activating an existing tab", moves: [{ type: "activate", key: "c:/fixture/notes/other.md" }], expectedSaves: 1 },
    { name: "saving the draft before switching", moves: [{ type: "draftKept", key: draftKey, text: draftText }, openSecond], expectedSaves: 0 },
    { name: "discarding before switching", moves: [{ type: "draftDiscard", key: draftKey }, openSecond], expectedSaves: 0 },
    { name: "typing more in the same tab", moves: [{ type: "draftChange", key: draftKey, text: "superseding text" }], expectedSaves: 0 },
    { name: "switching after autosave ran", moves: [openSecond], elapsed: VIEWER_DRAFT_DELAY_MS, expectedSaves: 1 }
  ])("issues the pending draft write exactly when needed after $name", ({ moves, elapsed = 0, expectedSaves }) => {
    const draftPath = "C:\\fixture\\notes\\one.md";
    const draftBaseline = "original";
    const draftBaselineHash = "hash-one";
    const actions: ViewerAction[] = [
      { type: "openFile", path: "C:\\fixture\\notes\\other.md", resolved: true },
      { type: "openFile", path: draftPath, resolved: true },
      { type: "draftStart", key: draftKey, baseline: draftBaseline, baselineHash: draftBaselineHash },
      { type: "draftChange", key: draftKey, text: draftText }
    ];
    const stateRef = { current: actions.reduce(viewerReducer, INITIAL_VIEWER_STATE) };
    const persistDraft = vi.fn();
    // Node has no DOM. Run the component's registered autosave and its React
    // cleanup against the same reducer-first state updates as the real Viewer.
    const effect = view.slice(view.indexOf("  useEffect(() => {", view.indexOf("const caseTwinHolds = ")), view.indexOf("  // When another tab"));
    const deps = {
      useEffect: (start: () => (() => void)) => start(),
      window: globalThis, VIEWER_DRAFT_DELAY_MS, mutationAvailable: true, draftKey, draftPath,
      draftText, draftBaseline, draftBaselineHash, draftsRead: true, draftUnreadable: false,
      storedWaiting: false, storedHeldBack: false, caseTwinHolds: false, draftOnDiskRef: { current: new Set() },
      viewerDraftStep, draftBase: (_key: string, base: string) => base, persistDraft, forgetStoredDraft: vi.fn(),
      liveSession: () => stateRef.current.session, viewerCaseTwinEditing
    };
    vi.useFakeTimers();
    try {
      const cleanup = new Function(...Object.keys(deps), "return " + effect.trim())(...Object.values(deps));
      vi.advanceTimersByTime(100);
      expect(persistDraft).not.toHaveBeenCalled();
      vi.advanceTimersByTime(elapsed);
      stateRef.current = moves.reduce(viewerReducer, stateRef.current);
      cleanup();
      vi.advanceTimersByTime(2 * VIEWER_DRAFT_DELAY_MS);
      expect(persistDraft).toHaveBeenCalledTimes(expectedSaves);
      if (expectedSaves) expect(persistDraft).toHaveBeenCalledWith(draftKey, draftPath, draftBaselineHash, draftText, false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("are saved only after the saved draft was read, and never over one waiting to be continued", () => {
    expect(viewerDraftStep({ read: false, waiting: false, dirty: true, onDisk: false })).toBe("none");
    expect(viewerDraftStep({ read: true, waiting: true, dirty: true, onDisk: true })).toBe("none");
    expect(viewerDraftStep({ read: true, waiting: false, dirty: true, onDisk: false })).toBe("save");
    // Text typed back to the file's own text: nothing is unsaved, so the draft goes.
    expect(viewerDraftStep({ read: true, waiting: false, dirty: false, onDisk: true })).toBe("forget");
    expect(viewerDraftStep({ read: true, waiting: false, dirty: false, onDisk: false })).toBe("none");
  });

  it("never touch the file: every draft command is path-based and goes to Code Hangar's data folder", () => {
    expect(api).toContain('"standalone_draft_save", { path, baseHash, text }');
    expect(api).toContain('"standalone_draft_read", { path }');
    expect(api).toContain('"standalone_draft_discard", { path }');
  });

  it("are saved while typing pauses, with Ctrl+S and Save draft, and say so", () => {
    expect(view).toContain("api.draftSave(path, baseHash, text)");
    expect(view).toContain("VIEWER_DRAFT_DELAY_MS");
    expect(view).toContain('event.key.toLowerCase() !== "s"');
    expect(view).toContain("void saveDraftNow()");
    expect(view).toContain("<NotebookPen size={15} /> Save draft");
    expect(VIEWER_COPY.draftSaved("14:32")).toBe("Draft saved 14:32");
    expect(VIEWER_COPY.draftSavedStatus).toContain("It isn't in the file yet");
  });

  it("run the save step before a waiting draft is brought back, so it is never overwritten", () => {
    const autosave = view.indexOf("const step = viewerDraftStep(");
    const restore = view.indexOf("// Edit text continues a waiting draft where it was left.");
    expect(autosave).toBeGreaterThan(-1);
    expect(restore).toBeGreaterThan(autosave);
  });

  it("are deleted after a real save, and a draft save still on its way can't bring one back", () => {
    const save = view.slice(view.indexOf("const saveToFile"), view.indexOf("const undoLastSave"));
    expect(save.indexOf("api.save(")).toBeGreaterThan(-1);
    expect(save.indexOf("api.save(")).toBeLessThan(save.indexOf("bumpDraftGeneration(key)"));
    // Only the draft continued here is named to the backend, and only one read and readable.
    expect(save).toContain("const continued = draftReadSettled(key) && !draftUnreadableRef.current.has(key) ? draftStampRef.current[key] ?? null : null;");
    expect(save).toContain("api.save(tab.path, draft.text, draft.baselineHash, reviewedAfterHash, continued)");
    // A draft the backend kept is never forgotten here: it is read again (or stays unreadable).
    const kept = save.slice(save.indexOf("if (result.draftKept) {"), save.indexOf("} else {"));
    expect(kept).toContain("resetDraftRead(key)");
    expect(kept).not.toContain("[key]: null");
    const deleted = save.slice(save.indexOf("} else {"));
    expect(deleted).toContain("setStoredDrafts((current) => ({ ...current, [key]: null }))");
    const persist = view.slice(view.indexOf("const persistDraft"), view.indexOf("const forgetStoredDraft"));
    expect(persist).toContain("keepViewerDraft(");
    expect(persist).toContain("api.draftDiscard(path)");
    const keep = view.slice(view.indexOf("export async function keepViewerDraft"), view.indexOf("export const VIEWER_COPY"));
    expect(keep).toContain("!== generation");
  });

  it("keep unsaved changes when a tab is closed", () => {
    const close = view.slice(view.indexOf("const closeTab"), view.indexOf("const onSurfaceKeyDown"));
    expect(close.indexOf("persistDraft(")).toBeLessThan(close.indexOf("requestConfirm("));
    expect(close).toContain("VIEWER_COPY.closeQuestion(target.name)");
    expect(VIEWER_COPY.closeQuestion("notas.md")).toContain("saved as a draft");
  });

  it("a kept draft that couldn't be read is never saved over or deleted, and the read can be tried again", () => {
    // Unreadable is not "no draft": typing saves nothing, typing back forgets nothing.
    expect(viewerDraftStep({ read: true, unreadable: true, waiting: false, dirty: true, onDisk: false })).toBe("none");
    expect(viewerDraftStep({ read: true, unreadable: true, waiting: false, dirty: false, onDisk: true })).toBe("none");
    const read = view.slice(view.indexOf("api.draftRead(path)"), view.indexOf("const bumpDraftGeneration"));
    expect(read).not.toMatch(/\.catch\(\(\) => setStoredDrafts\(\(current\) => \(\{ \.\.\.current, \[key\]: null \}\)\)\)/);
    expect(read).toContain("[key]: DRAFT_UNREADABLE");
    expect(read).toContain("VIEWER_COPY.draftUnreadable(name, viewerErrorText(error))");
    // Whether a draft is on disk comes only from a read that succeeded.
    expect(read).toContain("else draftOnDiskRef.current.delete(key)");
    // Ctrl+S, closing a tab and Discard go through these two, which refuse.
    const persist = view.slice(view.indexOf("const persistDraft"), view.indexOf("const forgetStoredDraft"));
    expect(persist.indexOf("draftUnreadableRef.current.has(key)")).toBeLessThan(persist.indexOf("api.draftSave("));
    const forget = view.slice(view.indexOf("const forgetStoredDraft"), view.indexOf("const storedEntry"));
    expect(forget.indexOf("draftUnreadableRef.current.has(key)")).toBeLessThan(forget.indexOf("api.draftDiscard("));
    // Edit text reads it again.
    const setMode = view.slice(view.indexOf("const setMode"), view.indexOf("const saveDraftNow"));
    expect(setMode).toContain("resetDraftRead(key)");
    const reset = view.slice(view.indexOf("const resetDraftRead"), view.indexOf("const persistDraft"));
    expect(reset).toContain("draftReadRef.current.delete(key)");
    expect(VIEWER_COPY.draftUnreadable("notas.md", "access denied")).toContain("won't save over it or delete it");
  });

  it("Discard changes deletes the draft too, after asking", () => {
    const discard = view.slice(view.indexOf("const discardDraft"), view.indexOf("const deleteWaitingDraft"));
    expect(discard.indexOf("requestConfirm(")).toBeLessThan(discard.indexOf("forgetStoredDraft("));
    expect(VIEWER_COPY.discardQuestion("notas.md")).toContain("Their draft is deleted too");
  });
});

describe("the real save keeps the text from before as an old copy", () => {
  it("names old copies the way the backend does", () => {
    expect(oldCopyExample("notas.md")).toBe("notas.old.md");
    expect(oldCopyExample("notas.md", 2)).toBe("notas.old.old.md");
    expect(oldCopyExample("archive.tar.gz")).toBe("archive.tar.old.gz");
    expect(oldCopyExample("Makefile")).toBe("Makefile.old");
    expect(oldCopyExample(".gitignore")).toBe(".gitignore.old");
  });

  it("says where the old copy is, and Undo puts that copy back", () => {
    expect(VIEWER_COPY.saved("notas.old.md")).toBe("Saved. The text from before is kept in Code Hangar's old copies folder as notas.old.md, so you can undo.");
    expect(VIEWER_COPY.saved("notas.old.md", "nextToFile")).toBe("Saved. The text from before is kept next to the file as notas.old.md, so you can undo.");
    expect(VIEWER_COPY.undoQuestion("notas.old.md")).toContain("kept as notas.old.md");
    expect(VIEWER_COPY.editQuestion("notas.md")).toContain("(like notas.old.md) in Code Hangar's own folder");
    const undo = view.slice(view.indexOf("const undoLastSave"), view.indexOf("const discardDraft"));
    expect(undo).toContain("api.oldCopyRestore(tab.path, 1, lastSaved.oldCopyHash, lastSaved.afterHash, lastSaved.oldCopyLocation ?? null)");
  });

  it("remembers the old copy a save kept, and forgets Undo after a put back", () => {
    const key = "c:/notes/notas.md";
    const actions: ViewerAction[] = [
      { type: "openFile", path: "C:\\notes\\notas.md", resolved: true, seq: 1 },
      { type: "draftStart", key, baseline: "a\n", baselineHash: "h-a" },
      { type: "draftChange", key, text: "b\n" },
      { type: "saved", key, content: "b\n", afterHash: "h-b", oldCopyHash: "h-a", oldCopyName: "notas.old.md" }
    ];
    let state = actions.reduce(viewerReducer, INITIAL_VIEWER_STATE);
    expect(state.session!.lastSaved[key]).toEqual({ afterHash: "h-b", oldCopyHash: "h-a", oldCopyName: "notas.old.md" });
    // A save that kept no old copy offers no Undo.
    state = viewerReducer(state, { type: "saved", key, content: "b\n", afterHash: "h-b" });
    expect(state.session!.lastSaved[key]).toBeUndefined();
  });

  it("puts back an interrupted save from its old copy, or from an older version's kept copy", () => {
    const putBack = view.slice(view.indexOf("const putBackInterrupted"), view.indexOf("const keepInterrupted"));
    expect(putBack).toContain("api.oldCopyRestore(tab.path, interrupted.oldCopyDepth, interrupted.beforeHash, expected, interrupted.oldCopyLocation ?? null)");
    expect(putBack).toContain("api.versionRestore(tab.path, String(interrupted.versionId), expected)");
  });
});

describe("old 8-bit (code page) and UTF-16 files", () => {
  it("are editable in Viewer; only text Code Hangar can't read exactly stays read-only", () => {
    for (const encoding of [null, "utf-8", "utf-8-bom", "utf-16le", "utf-16be", "windows-1252", "windows-1251", "windows-932"]) {
      expect(viewerEncodingEditReason(encoding)).toBeNull();
    }
    expect(viewerEncodingEditReason("not-utf-8")).toContain("can't read this file's text exactly");
  });

  it("stay read-only in projects, which are saved as UTF-8 only", () => {
    expect(textEncodingEditable({ state: "ready", textEncoding: "windows-1251" })).toBe(false);
    expect(encodingEditReason("windows-1251")).toBe("This file isn't saved as UTF-8, so Code Hangar can show it but not edit it.");
  });

  it("name the code page in plain words", () => {
    expect(isCodePageEncoding("windows-1252")).toBe(true);
    expect(isCodePageEncoding("utf-8")).toBe(false);
    expect(codePageLabel("windows-1252")).toBe("Western European (Windows-1252)");
    expect(codePageLabel("windows-1251")).toBe("Cyrillic (Windows-1251)");
    expect(codePageLabel("windows-99999")).toBe("code page 99999");
    expect(encodingReadingNotice("windows-1251")).toBe("This file isn't saved as UTF-8. Code Hangar shows it as Windows-1251 text, this PC's own code page.");
    expect(encodingReadingNotice("windows-1252")).toContain("Western European (Windows-1252)");
    expect(viewerEncodingEditNote("windows-1252")).toContain("Saving keeps it that way, and Code Hangar tells you if you type a character it can't hold.");
    expect(viewerEncodingEditNote("utf-16le")).toBe("This file is saved as UTF-16 text. Saving keeps it that way.");
    expect(viewerEncodingEditNote("utf-8")).toBeNull();
  });
});

describe("the startup tidy-up notice", () => {
  it("is shown once, and only when the sweep removed something", () => {
    expect(app).toContain('if (backendNotice?.code === "leftover_looks_removed" || backendNotice?.code === "data_file_shrunk")');
    const branch = app.slice(app.indexOf('if (backendNotice?.code === "leftover_looks_removed" || backendNotice?.code === "data_file_shrunk")'));
    expect(branch.slice(0, 400)).toContain("showMoment({");
    // It rides the one-time startup check that also carries the Start over notice.
    const once = app.indexOf("startOverNoticeCheckedRef.current = true;");
    expect(once).toBeGreaterThan(-1);
    expect(app.indexOf('backendNotice?.code === "leftover_looks_removed"')).toBeGreaterThan(once);
  });
});
