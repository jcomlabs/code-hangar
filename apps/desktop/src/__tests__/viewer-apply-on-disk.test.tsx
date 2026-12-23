// Review change found the file changed on disk under unsaved edits. The app
// used to say only "Code Hangar doesn't merge the two versions" and list three
// manual steps, although the three-way apply already existed for a put back.
// Now the person can choose "Apply my changes on top of the file as it is now":
// their edits (old baseline to their text) are made in the current text, bound
// to its fresh hash so Save goes through Review as usual. On a conflict nothing
// is applied and the manual steps stay.
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { viewerPathKey } from "../standalone/standaloneRouting";
import { INITIAL_VIEWER_STATE, viewerDraftDirty, viewerReducer, type ViewerAction, type ViewerState } from "../standalone/standaloneSession";
import type { StandaloneDocument } from "../standalone/standaloneTypes";
import type { FilePreview } from "../types";
import { APPLY_ON_TOP_OF_DISK_LABEL, TextEditReviewError } from "../views/project-center/PreviewPane";
import { runViewerApplyOnTopOfDisk, VIEWER_COPY } from "../views/StandaloneDocumentView";

const view = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8") as string;
const pane = readFileSync(new URL("../views/project-center/PreviewPane.tsx", import.meta.url), "utf8") as string;

const PATH = "C:\\notes\\plan.md";
const KEY = viewerPathKey(PATH);
const STARTED = "one\ntwo\nthree\nfour\nfive\n";
/** The person's edit: a line added at the end. */
const MINE = "one\ntwo\nthree\nfour\nfive\nsix\n";
/** Another app changed the first line while the person was editing. */
const ON_DISK = "ONE\ntwo\nthree\nfour\nfive\n";
const CHANGED_ON_DISK = "Change review stopped: the file changed on disk. Reload it before reviewing your draft.";

function doc(source: string, hash: string): StandaloneDocument {
  const preview: FilePreview = {
    nodeId: -1, projectId: -1, path: PATH, displayPath: PATH, displayName: "plan.md", mode: "source", state: "ready", fileKind: "markdown",
    truncated: false, previewLimitBytes: 1_048_576, wasRevealed: false, source, renderedHtml: null, headings: [], links: [], sizeBytes: source.length
  };
  return { inputPath: PATH, folder: "C:\\notes", preview, contentHash: hash, facts: { encoding: "utf-8", sizeBytes: source.length }, editable: true, notEditableReason: null, interruptedSave: null, identity: null };
}

function editing(text = MINE): { ref: { current: ViewerState }; dispatch: (action: ViewerAction) => void } {
  const ref = { current: [
    { type: "openFile", path: PATH, resolved: true, seq: 1 },
    { type: "editOn", key: KEY },
    { type: "setMode", key: KEY, mode: "edit" },
    { type: "draftStart", key: KEY, baseline: STARTED, baselineHash: "h-started" },
    { type: "draftChange", key: KEY, text }
  ].reduce((state, action) => viewerReducer(state, action as ViewerAction), INITIAL_VIEWER_STATE) };
  return { ref, dispatch: (action) => { ref.current = viewerReducer(ref.current, action); } };
}

const apply = (viewer: ReturnType<typeof editing>, readFile: () => Promise<StandaloneDocument>) =>
  runViewerApplyOnTopOfDisk({ key: KEY, currentDraft: () => viewer.ref.current.session?.drafts[KEY], readFile, dispatch: viewer.dispatch });

describe("Apply my changes on top of the file as it is now", () => {
  it("makes the person's edits in the current text and binds the draft to its fresh hash", async () => {
    const viewer = editing();
    expect(await apply(viewer, async () => doc(ON_DISK, "h-disk"))).toEqual({ status: "applied" });
    const draft = viewer.ref.current.session!.drafts[KEY];
    expect(draft).toEqual({ baseline: ON_DISK, baselineHash: "h-disk", text: "ONE\ntwo\nthree\nfour\nfive\nsix\n" });
    expect(viewerDraftDirty(draft)).toBe(true);
  });

  it("keeps what was typed while the file was being read", async () => {
    const viewer = editing();
    let release!: (value: StandaloneDocument) => void;
    const applying = apply(viewer, () => new Promise((done) => { release = done; }));
    viewer.dispatch({ type: "draftChange", key: KEY, text: "one\ntwo\nthree, edited\nfour\nfive\nsix\n" });
    release(doc(ON_DISK, "h-disk"));
    expect(await applying).toEqual({ status: "applied" });
    expect(viewer.ref.current.session!.drafts[KEY].text).toBe("ONE\ntwo\nthree, edited\nfour\nfive\nsix\n");
  });

  it("refuses on a conflict and leaves the draft exactly as it was", async () => {
    const viewer = editing("uno\ntwo\nthree\nfour\nfive\n");
    const before = viewer.ref.current;
    expect(await apply(viewer, async () => doc(ON_DISK, "h-disk"))).toEqual({ status: "conflict", where: "line 1" });
    expect(viewer.ref.current).toBe(before);
    expect(VIEWER_COPY.diskConflict("plan.md", "line 1")).toContain("Follow the steps below.");
  });

  it("applies nothing when the file didn't change, the text is kept after a put back, or nothing is unsaved", async () => {
    const viewer = editing();
    const before = viewer.ref.current;
    expect(await apply(viewer, async () => doc(STARTED, "h-started"))).toEqual({ status: "unchanged" });
    expect(viewer.ref.current).toBe(before);
    // Text typed during a put back keeps its own choice.
    viewer.dispatch({ type: "restored", key: KEY, keepDraft: true, restoredHash: "h-restored" });
    const read = vi.fn(async () => doc(ON_DISK, "h-disk"));
    expect(await apply(viewer, read)).toEqual({ status: "nothing" });
    expect(read).not.toHaveBeenCalled();
    const clean = editing(STARTED);
    expect(await apply(clean, read)).toEqual({ status: "nothing" });
  });

  it("the reducer refuses a rebase onto other text, another baseline, or text kept after a put back", () => {
    const viewer = editing();
    const now = viewer.ref.current;
    const rebase = { type: "draftRebaseOnDisk", key: KEY, baseline: ON_DISK, baselineHash: "h-disk", text: "x", fromText: MINE, fromBaselineHash: "h-started" } as const;
    expect(viewerReducer(now, { ...rebase, fromText: "other" })).toBe(now);
    expect(viewerReducer(now, { ...rebase, fromBaselineHash: "h-other" })).toBe(now);
    viewer.dispatch({ type: "restored", key: KEY, keepDraft: true, restoredHash: "h-restored" });
    const afterPutBack = viewer.ref.current;
    expect(viewerReducer(afterPutBack, rebase)).toBe(afterPutBack);
  });

  it("the changed-on-disk box offers the apply where the editor can rebind, and keeps the manual steps", () => {
    const offered = renderToStaticMarkup(<TextEditReviewError message={CHANGED_ON_DISK} onApplyOnTop={() => undefined} applyMessage="Your changes weren&#x27;t applied." />);
    expect(offered).toContain(APPLY_ON_TOP_OF_DISK_LABEL);
    expect(offered).not.toContain("doesn&#x27;t merge the two versions");
    for (const step of ["Copy text", "Discard changes", "Review change again"]) expect(offered).toContain(step);
    expect(offered).toContain('role="status"');
    // Where the editor can't rebind (no applyOnTopOfDisk passed), nothing is offered.
    const plain = renderToStaticMarkup(<TextEditReviewError message={CHANGED_ON_DISK} />);
    expect(plain).not.toContain(APPLY_ON_TOP_OF_DISK_LABEL);
    expect(plain).toContain("doesn&#x27;t merge the two versions");
    // Viewer wires it, never for text kept after a put back.
    expect(view).toContain("applyOnTopOfDisk: draft?.afterPutBack ? undefined : () => applyOnTopOfDisk()");
    expect(pane).toContain("onApplyOnTop={editor.applyOnTopOfDisk && editor.dirty ?");
  });
});
