import { afterEach, describe, expect, it } from "vitest";
import { catalogRemovalDraftCount } from "../catalogRemovalDrafts";
import { dispatchFileDraft, getFileDraftSnapshot } from "../fileDraftStore";
import { discardAllValueDrafts, getValueDraftSnapshot, reconcileValueDrafts, setValueDraft } from "../valueDrafts";
import type { EditableValueSet } from "../types";

const values: EditableValueSet = {
  nodeId: 9, path: "C:\\synthetic\\A\\config.json", format: "json", sourceHash: "synthetic-before",
  values: [{ id: "json:10:13", path: "name", label: "Name", kind: "string", displayValue: "a", rawValue: '"a"', startByte: 10, endByte: 13 }]
};
const count = (projectIds: readonly number[] | null) => catalogRemovalDraftCount(projectIds, getFileDraftSnapshot(), getValueDraftSnapshot());

afterEach(() => { dispatchFileDraft({ type: "discard-all" }); discardAllValueDrafts(); });

describe("catalog removal consults current in-memory drafts", () => {
  it("blocks dirty text only for its owning project, including identical node IDs in another membership", () => {
    dispatchFileDraft({ type: "open", file: { projectId: 1, nodeId: 9, displayName: "README.md", baseline: "original" } });
    dispatchFileDraft({ type: "open", file: { projectId: 2, nodeId: 9, displayName: "README.md", baseline: "original" } });
    expect(count([1])).toBe(0);
    dispatchFileDraft({ type: "change", key: "1:9", text: "retained draft" });
    expect(count([1])).toBe(1);
    expect(count([2])).toBe(0);
    expect(count(null)).toBe(1);
    expect(getFileDraftSnapshot()["1:9"].text).toBe("retained draft");
  });

  it("counts Values conflicts and text drafts for reset without discarding or rebasing either", () => {
    dispatchFileDraft({ type: "open", file: { projectId: 2, nodeId: 9, displayName: "README.md", baseline: "original" } });
    dispatchFileDraft({ type: "change", key: "2:9", text: "text draft" });
    setValueDraft(1, values, values.values[0], "value draft");
    reconcileValueDrafts(1, { ...values, sourceHash: "synthetic-external-change" });
    const before = getValueDraftSnapshot();
    expect(count([1])).toBe(1);
    expect(count([2])).toBe(1);
    expect(count(null)).toBe(2);
    expect(getValueDraftSnapshot()).toBe(before);
    expect(before["1:9"].drafts[0]).toMatchObject({ text: "value draft", originalSourceHash: "synthetic-before", expectedSourceHash: "synthetic-before" });
    expect(before["1:9"].drafts[0].conflict).not.toBeNull();
  });

  it("unblocks only after apply or an explicit discard removes the current unsaved state", () => {
    dispatchFileDraft({ type: "open", file: { projectId: 1, nodeId: 9, displayName: "README.md", baseline: "original" } });
    dispatchFileDraft({ type: "change", key: "1:9", text: "new text" });
    expect(count([1])).toBe(1);
    dispatchFileDraft({ type: "applied", key: "1:9", text: "new text" });
    expect(count([1])).toBe(0);
    setValueDraft(1, values, values.values[0], "new value");
    expect(count([1])).toBe(1);
    discardAllValueDrafts();
    expect(count([1])).toBe(0);
  });
});
