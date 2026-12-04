// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import * as backendMessage from "../backendMessage";
import { backendErrorLine, presentBackendMessage, savedDespiteError } from "../backendMessage";

// edit_snapshot.rs returns these AFTER the file on disk was replaced. Each one
// must read as saved-with-a-problem, never as "Couldn't save", and must keep the
// sentence that says the previous version is still there to restore.
const UNCHECKED = "The file was saved, but Code Hangar couldn't check it afterwards (Access is denied. (os error 5)).";
const MISMATCH = "The saved file doesn't match what you asked for. The previous version is still kept, so you can restore it from the file's previous versions.";
const UNRECORDED = "The file was saved, but Code Hangar couldn't finish recording its previous version (database is locked). The previous version is still kept.";

describe("a save that wrote the file but then hit a problem", () => {
  it.each([UNCHECKED, MISMATCH, UNRECORDED, `file read error: ${UNCHECKED}`])("never reads as a failed save: %s", (raw) => {
    for (const action of ["save", "undo", "restore this version", "undo this AI change"]) {
      const line = backendErrorLine(raw, action);
      expect(line, action).toMatch(/^Saved, but /);
      expect(line, action).not.toMatch(/Couldn't (?:save|undo|restore)/);
      expect(line, action).toContain("The previous version is still kept, so you can restore it from Previous versions.");
      // A Windows error code is detail about the check afterwards, never the reason.
      expect(line, action).not.toMatch(/os error|denied access/i);
    }
  });

  it("keeps the Windows reason as detail, and the raw text under Technical details", () => {
    const message = presentBackendMessage(UNCHECKED, { action: "save" });
    expect(message.headline).toBe("Saved, but Code Hangar couldn't check the result.");
    expect(message.detail).toContain("Windows denied access to a file");
    expect(message.technical).toBe(UNCHECKED);
  });

  it("tells whether the file holds the new text", () => {
    expect(savedDespiteError(UNCHECKED)).toBe("saved");
    expect(savedDespiteError(UNRECORDED)).toBe("saved");
    expect(savedDespiteError("The change was saved, but Code Hangar couldn't clear the pending suggestion.")).toBe("saved");
    expect(savedDespiteError(new Error(MISMATCH))).toBe("savedDifferent");
    expect(savedDespiteError("Not saved: the file changed since you opened it. Nothing was saved.")).toBeNull();
    expect(savedDespiteError("Access is denied. (os error 5)")).toBeNull();
  });
});

// Run the real App callbacks, as mutation-lifecycle-regressions does.
const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

function appCallback<T>(name: string, nextName: string, bindings: Record<string, unknown>): T {
  const start = app.indexOf(`const ${name} = useCallback`);
  const end = app.indexOf(`const ${nextName} = useCallback`, start);
  if (start < 0 || end < 0) throw new Error(`Missing callback boundary for ${name}`);
  const { outputText } = ts.transpileModule(app.slice(start, end), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
  });
  const scope = { ...backendMessage, ...bindings };
  const create = new Function(...Object.keys(scope), "useCallback", `${outputText}\nreturn ${name};`);
  return create(...Object.values(scope), (callback: unknown) => callback) as T;
}

function saveHarness(rejection: unknown) {
  const bindings = {
    changesUnlocked: true,
    preview: { nodeId: 9, projectId: 4, displayName: "README.md", source: "old" },
    activeDraft: { baseline: "old", text: "new" },
    activeDraftKey: "4:9",
    editDraft: "new",
    beginFileWrite: () => () => undefined,
    api: { writeFileContent: vi.fn(async () => { throw rejection; }) },
    dispatchFileDraft: vi.fn(),
    setEditUndo: vi.fn(),
    setPreview: vi.fn(),
    invalidatePreviewCache: vi.fn(),
    refreshWrittenFile: vi.fn(async () => undefined),
    setStatusText: vi.fn(),
    setEditSaving: vi.fn()
  };
  return { bindings, save: appCallback<(hash: string) => Promise<boolean>>("saveEditedFile", "discardTextDraft", bindings) };
}

function undoHarness(rejection: unknown) {
  const bindings = {
    editUndo: { nodeId: 9, projectId: 4, previous: "old", applied: "new" },
    changesUnlocked: true,
    requestConfirm: vi.fn(async () => true),
    beginFileWrite: () => () => undefined,
    api: { writeFileContent: vi.fn(async () => { throw rejection; }) },
    fileDraftKey: (projectId: number, nodeId: number) => `${projectId}:${nodeId}`,
    dispatchFileDraft: vi.fn(),
    setEditUndo: vi.fn(),
    setPreview: vi.fn(),
    invalidatePreviewCache: vi.fn(),
    refreshWrittenFile: vi.fn(async () => undefined),
    setStatusText: vi.fn(),
    setEditSaving: vi.fn()
  };
  return { bindings, undo: appCallback<() => Promise<void>>("undoEditedFile", "openRewrite", bindings) };
}

describe("Edit text after a save that wrote the file but reported a problem", () => {
  it("stops showing text that is already on disk as an unsaved draft", async () => {
    const h = saveHarness(UNCHECKED);
    await expect(h.save("hash")).resolves.toBe(true);
    expect(h.bindings.dispatchFileDraft).toHaveBeenCalledExactlyOnceWith({ type: "applied", key: "4:9", text: "new" });
    expect(h.bindings.setPreview).toHaveBeenCalledOnce();
    expect(h.bindings.invalidatePreviewCache).toHaveBeenCalledExactlyOnceWith(9);
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringMatching(/^Saved, but Code Hangar couldn't check the result\./));
    // No Undo from here: the exact earlier bytes weren't returned. Previous versions has them.
    expect(h.bindings.setEditUndo).not.toHaveBeenCalled();
  });

  it("keeps the draft unsaved when the file holds something other than your text", async () => {
    const h = saveHarness(MISMATCH);
    await expect(h.save("hash")).resolves.toBe(true);
    expect(h.bindings.dispatchFileDraft).not.toHaveBeenCalled();
    expect(h.bindings.setPreview).not.toHaveBeenCalled();
    expect(h.bindings.invalidatePreviewCache).toHaveBeenCalledExactlyOnceWith(9);
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("previous version is still kept"));
  });

  it("still reads a real refusal as not saved, and keeps the review open", async () => {
    const h = saveHarness("Not saved: the file changed since you opened it. Nothing was saved.");
    await expect(h.save("hash")).resolves.toBe(false);
    expect(h.bindings.dispatchFileDraft).not.toHaveBeenCalled();
    expect(h.bindings.invalidatePreviewCache).not.toHaveBeenCalled();
  });

  it("an undo that wrote the earlier version shows it, instead of the undone text", async () => {
    const h = undoHarness(UNRECORDED);
    await h.undo();
    expect(h.bindings.setEditUndo).toHaveBeenCalledExactlyOnceWith(null);
    expect(h.bindings.dispatchFileDraft).toHaveBeenCalledExactlyOnceWith({ type: "restored", key: "4:9", previousApplied: "new", text: "old" });
    expect(h.bindings.invalidatePreviewCache).toHaveBeenCalledExactlyOnceWith(9);
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringMatching(/^Saved, but /));
  });

  it("an undo that was refused changes nothing in the editor", async () => {
    const h = undoHarness("Not saved: the file changed since your last save. Nothing was saved.");
    await h.undo();
    expect(h.bindings.setEditUndo).not.toHaveBeenCalled();
    expect(h.bindings.dispatchFileDraft).not.toHaveBeenCalled();
    expect(h.bindings.invalidatePreviewCache).not.toHaveBeenCalled();
  });
});

describe("other places that restore a version use the same presenter", () => {
  it("Previous versions never adds a fixed \"Couldn't restore\" prefix", () => {
    const history = readFileSync(new URL("../views/project-center/PreviousVersions.tsx", import.meta.url), "utf8") as string;
    expect(history).not.toContain("Couldn't restore this version: ${");
    expect(history).not.toContain("Couldn't undo this AI change: ${");
    expect(history).toContain("backendErrorLine(error, \"restore this version\")");
    expect(history).toContain("backendErrorLine(error, \"undo this AI change\")");
    expect(history).toContain("if (savedDespiteError(error)) {");
  });

  it("a Jev refusal that asks for Check again unlinks the backup, so the button works", () => {
    const jev = readFileSync(new URL("../views/DecisionProviderReview.tsx", import.meta.url), "utf8") as string;
    // jev-review-lifecycle runs prepare and send and checks the call itself.
    expect((jev.match(/onCheckOutdated\?\.\(\);/g) ?? []).length).toBe(2);
    const card = readFileSync(new URL("../views/DecisionAssessmentCard.tsx", import.meta.url), "utf8") as string;
    expect(card).toContain("onCheckOutdated={onCheckOutdated}");
    const review = readFileSync(new URL("../views/ReviewImpactView.tsx", import.meta.url), "utf8") as string;
    expect(review).toContain("onCheckOutdated={unlinkOutdatedBackup}");
    expect(app).toContain("unlinkOutdatedBackup={() => setMutationBackupId(null)}");
  });
});
