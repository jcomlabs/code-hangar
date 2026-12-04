import { describe, expect, it } from "vitest";
import { fileDraftKey, hasDraftChanges, preserveDraftLineEndings, reduceFileDrafts } from "../fileDrafts";

const first = { nodeId: 7, projectId: 1, displayName: "README.md", baseline: "# Original\r\n" };
const second = { ...first, nodeId: 8, displayName: "Other.md" };
const key = fileDraftKey(first.projectId, first.nodeId);

describe("unsaved file drafts", () => {
  it("preserves Windows line endings after textarea normalization", () => {
    expect(preserveDraftLineEndings("# Title\n\nEdited\n", "# Title\r\n\r\nOriginal\r\n")).toBe("# Title\r\n\r\nEdited\r\n");
    expect(preserveDraftLineEndings("# Title\nEdited\n", "# Title\nOriginal\n")).toBe("# Title\nEdited\n");
  });
  it("retains edits when another file opens and when refreshed bytes arrive", () => {
    let state = reduceFileDrafts({}, { type: "open", file: first });
    state = reduceFileDrafts(state, { type: "change", key, text: "# My edit\r\n" });
    state = reduceFileDrafts(state, { type: "open", file: second });
    state = reduceFileDrafts(state, { type: "open", file: { ...first, baseline: "Changed externally" } });
    expect(state[key]).toMatchObject({ baseline: first.baseline, text: "# My edit\r\n" });
    expect(hasDraftChanges(state[key])).toBe(true);
  });

  it("keeps the same node in different project memberships separate", () => {
    let state = reduceFileDrafts({}, { type: "open", file: first });
    state = reduceFileDrafts(state, { type: "change", key, text: "Private draft" });
    state = reduceFileDrafts(state, { type: "open", file: { ...first, projectId: 2 } });
    expect(state[fileDraftKey(2, first.nodeId)].text).toBe(first.baseline);
    expect(state[key].text).toBe("Private draft");
  });

  it("marks only the submitted version applied, retaining edits made while it completed", () => {
    let state = reduceFileDrafts({}, { type: "open", file: first });
    state = reduceFileDrafts(state, { type: "change", key, text: "Further edit" });
    state = reduceFileDrafts(state, { type: "applied", key, text: "Submitted edit" });
    expect(state[key]).toMatchObject({ baseline: "Submitted edit", text: "Further edit" });
    expect(hasDraftChanges(state[key])).toBe(true);
  });

  it("restores exact mixed endings without normalizing through the version being undone", () => {
    const original = "a\r\nb\n";
    const applied = "a\nb\n";
    let state = reduceFileDrafts({}, { type: "open", file: { ...first, baseline: original } });
    state = reduceFileDrafts(state, { type: "change", key, text: applied });
    state = reduceFileDrafts(state, { type: "applied", key, text: applied });
    state = reduceFileDrafts(state, { type: "restored", key, previousApplied: applied, text: original });
    expect(state[key]).toMatchObject({ baseline: original, text: original });
    expect(hasDraftChanges(state[key])).toBe(false);
  });

  it("updates a restored baseline but retains a newer draft entered during confirmation or IO", () => {
    let state = reduceFileDrafts({}, { type: "open", file: { ...first, baseline: "Applied\n" } });
    state = reduceFileDrafts(state, { type: "change", key, text: "Newer draft\n" });
    state = reduceFileDrafts(state, { type: "restored", key, previousApplied: "Applied\n", text: "Previous\r\n" });
    expect(state[key]).toMatchObject({ baseline: "Previous\r\n", text: "Newer draft\n" });
  });

  it("allows explicit discard to reseed from fresh disk bytes without losing other drafts", () => {
    let state = reduceFileDrafts({}, { type: "open", file: first });
    state = reduceFileDrafts(state, { type: "open", file: second });
    state = reduceFileDrafts(state, { type: "discard", key });
    state = reduceFileDrafts(state, { type: "open", file: { ...first, baseline: "Fresh disk" } });
    expect(state[key].text).toBe("Fresh disk");
    expect(state[fileDraftKey(1, 8)]).toBeDefined();
    expect(reduceFileDrafts(state, { type: "discard-all" })).toEqual({});
  });
});
