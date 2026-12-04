// The project editor's "This file changed on disk" box now offers "Apply my
// changes on top of the file as it is now", like Viewer: the person's edits
// (the text the draft started from to their text) are made in the file's
// current text, and the draft is rebound to that text, so Review change and
// Save go through as usual. On a conflict nothing changes and the manual
// steps stay.
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { setEditClosing } from "../editLifecycle";
import { applyFileDraftOnTopOfDisk, FILE_DRAFT_APPLY_COPY, fileDraftApplyResult } from "../fileDraftApplyOnDisk";
import { dispatchFileDraft, getFileDraftSnapshot } from "../fileDraftStore";
import { hasDraftChanges, reduceFileDrafts } from "../fileDrafts";
import { APPLY_ON_TOP_OF_DISK_LABEL, TextEditReviewError } from "../views/project-center/PreviewPane";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

const STARTED = "one\ntwo\nthree\nfour\nfive\n";
/** The person's edit: a line added at the end. */
const MINE = "one\ntwo\nthree\nfour\nfive\nsix\n";
/** Another app changed the first line while the person was editing. */
const ON_DISK = "ONE\ntwo\nthree\nfour\nfive\n";
const KEY = "8:71";
const file = { nodeId: 71, projectId: 8, displayName: "plan.md", path: "C:\\Projects\\Alpha\\plan.md", baseline: STARTED };
const CHANGED_ON_DISK = "Change review stopped: the file changed on disk. Reload it before reviewing your draft.";

function editing(text = MINE) {
  dispatchFileDraft({ type: "open", file });
  dispatchFileDraft({ type: "change", key: KEY, text });
}

beforeEach(() => { setEditClosing(false); dispatchFileDraft({ type: "discard-all" }); });

describe("Apply my changes on top, in the project editor", () => {
  it("makes the person's edits in the current text and binds the draft to it", async () => {
    editing();
    const outcome = await applyFileDraftOnTopOfDisk(KEY, async () => ON_DISK);
    expect(outcome).toEqual({ status: "applied", onDisk: ON_DISK });
    const draft = getFileDraftSnapshot()[KEY];
    expect(draft.baseline).toBe(ON_DISK);
    expect(draft.text).toBe("ONE\ntwo\nthree\nfour\nfive\nsix\n");
    expect(hasDraftChanges(draft)).toBe(true);
    expect(fileDraftApplyResult(outcome, "plan.md", KEY)).toEqual({ applied: true, message: FILE_DRAFT_APPLY_COPY.applied("plan.md") });
  });

  it("uses the text in the draft when the read returns", async () => {
    editing();
    let release!: (value: string) => void;
    const applying = applyFileDraftOnTopOfDisk(KEY, () => new Promise((done) => { release = done; }));
    dispatchFileDraft({ type: "change", key: KEY, text: "one\ntwo\nthree, edited\nfour\nfive\nsix\n" });
    release(ON_DISK);
    expect((await applying).status).toBe("applied");
    expect(getFileDraftSnapshot()[KEY].text).toBe("ONE\ntwo\nthree, edited\nfour\nfive\nsix\n");
  });

  it("refuses on a conflict, leaves the draft exactly as it was and names the lines", async () => {
    editing("uno\ntwo\nthree\nfour\nfive\n");
    const before = getFileDraftSnapshot();
    const outcome = await applyFileDraftOnTopOfDisk(KEY, async () => ON_DISK);
    expect(outcome).toEqual({ status: "conflict", where: "line 1" });
    expect(getFileDraftSnapshot()).toBe(before);
    const result = fileDraftApplyResult(outcome, "plan.md", KEY);
    expect(result.applied).toBe(false);
    expect(result.message).toContain("line 1 of your text changed on disk too");
    expect(result.message).toContain("Follow the steps below.");
    // Texts too far apart to line up don't borrow Viewer's put back wording.
    expect(FILE_DRAFT_APPLY_COPY.conflict("plan.md", null)).not.toContain("put back");
  });

  it("applies nothing when the file didn't change, can't be read, or nothing is unsaved", async () => {
    editing();
    const before = getFileDraftSnapshot();
    expect(await applyFileDraftOnTopOfDisk(KEY, async () => STARTED)).toEqual({ status: "unchanged" });
    expect(await applyFileDraftOnTopOfDisk(KEY, async () => null)).toEqual({ status: "unreadable" });
    expect(getFileDraftSnapshot()).toBe(before);
    dispatchFileDraft({ type: "discard-all" });
    editing(STARTED);
    const read = vi.fn(async () => ON_DISK);
    expect(await applyFileDraftOnTopOfDisk(KEY, read)).toEqual({ status: "nothing" });
    expect(read).not.toHaveBeenCalled();
  });

  it("applies nothing when the draft was saved or discarded during the read, or the window is closing", async () => {
    editing();
    const saved = applyFileDraftOnTopOfDisk(KEY, async () => {
      dispatchFileDraft({ type: "applied", key: KEY, text: MINE });
      return ON_DISK;
    });
    expect(await saved).toEqual({ status: "nothing" });
    expect(getFileDraftSnapshot()[KEY]).toMatchObject({ baseline: MINE, text: MINE });
    dispatchFileDraft({ type: "discard-all" });
    editing();
    const before = getFileDraftSnapshot();
    const closing = applyFileDraftOnTopOfDisk(KEY, async () => { setEditClosing(true); return ON_DISK; });
    expect(await closing).toEqual({ status: "nothing" });
    expect(getFileDraftSnapshot()).toBe(before);
  });

  it("the reducer refuses a rebase onto other text or another baseline", () => {
    editing();
    const now = getFileDraftSnapshot();
    const rebase = { type: "rebaseOnDisk", key: KEY, baseline: ON_DISK, text: "x", fromText: MINE, fromBaseline: STARTED } as const;
    expect(reduceFileDrafts(now, { ...rebase, fromText: "other" })).toBe(now);
    expect(reduceFileDrafts(now, { ...rebase, fromBaseline: "other" })).toBe(now);
    expect(reduceFileDrafts(now, rebase)[KEY]).toMatchObject({ baseline: ON_DISK, text: "x" });
  });

  it("App wires the apply into the project editor and holds the editor while it reads", () => {
    expect(app).toContain("applyOnTopOfDisk: applyEditOnTopOfDisk");
    const start = app.indexOf("const applyEditOnTopOfDisk = useCallback(");
    const body = app.slice(start, app.indexOf("const revertEditedFile = useCallback(", start));
    expect(start).toBeGreaterThanOrEqual(0);
    // Read-only and close-aware while the read runs, released either way.
    expect(body).toContain("setEditSaving(true)");
    expect(body).toContain("beginFileWrite(`Applying your changes to ${displayName}`)");
    expect(body).toContain("finishWrite?.();");
    expect(body).toContain("setEditSaving(false)");
    // A fresh, whole, editable read of the same file; nothing is written to disk.
    expect(body).toContain('api.filePreview(nodeId, "source", false, previewPolicy, projectId)');
    expect(body).toContain("!fresh.truncated && !fresh.wasRevealed && textEncodingEditable(fresh)");
    expect(body).not.toContain("writeFileContent");
    const offered = renderToStaticMarkup(<TextEditReviewError message={CHANGED_ON_DISK} onApplyOnTop={() => undefined} />);
    expect(offered).toContain(APPLY_ON_TOP_OF_DISK_LABEL);
  });
});
