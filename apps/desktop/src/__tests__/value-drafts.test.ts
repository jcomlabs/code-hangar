import { afterEach, describe, expect, it } from "vitest";
import type { EditableValue, EditableValueSet } from "../types";
import { completeValueDraftApply, discardAllValueDrafts, discardValueDrafts, getValueDraftSnapshot, reconcileValueDraftFile, reconcileValueDrafts, setValueDraft, subscribeValueDrafts, type KnownValueApply, type ValueDraftFile } from "../valueDrafts";

const first: EditableValue = { id: "json:10:13", path: "name", label: "Name", kind: "string", displayValue: "a", rawValue: '"a"', startByte: 10, endByte: 13 };
const second: EditableValue = { id: "json:20:21", path: "retries", label: "Retries", kind: "number", displayValue: "3", rawValue: "3", startByte: 20, endByte: 21 };
const initial: EditableValueSet = { nodeId: 9, path: "C:\\Projects\\A\\config.json", format: "json", sourceHash: "original-hash", values: [first, second] };
const afterFirst = { ...first, id: "json:10:16", displayValue: "long", rawValue: '"long"', endByte: 16 };
const shiftedSecond = { ...second, id: "json:23:24", startByte: 23, endByte: 24 };
const updated: EditableValueSet = { ...initial, sourceHash: "after-known-apply", values: [afterFirst, shiftedSecond] };

function createDrafts() {
  setValueDraft(1, initial, first, "long");
  setValueDraft(1, initial, second, "7");
  const file = getValueDraftSnapshot()["1:9"];
  const applied: KnownValueApply = {
    draftKey: file.drafts.find((draft) => draft.value.id === first.id)!.key,
    beforeHash: initial.sourceHash,
    afterHash: updated.sourceHash,
    beforeValue: first,
    afterValue: afterFirst
  };
  return { file, applied };
}

afterEach(discardAllValueDrafts);

describe("in-memory value drafts", () => {
  it("retains unsaved values without any mounted editor and keeps projects separate", () => {
    const unsubscribe = subscribeValueDrafts(() => undefined);
    setValueDraft(1, initial, first, "draft for A");
    setValueDraft(2, initial, first, "draft for B");
    unsubscribe();
    reconcileValueDrafts(1, initial);
    expect(getValueDraftSnapshot()["1:9"].drafts[0].text).toBe("draft for A");
    expect(getValueDraftSnapshot()["2:9"].drafts[0].text).toBe("draft for B");
    discardValueDrafts(1, 9);
    expect(getValueDraftSnapshot()["1:9"]).toBeUndefined();
    expect(getValueDraftSnapshot()["2:9"].drafts).toHaveLength(1);
  });

  it("applying one value preserves another draft at its exactly shifted unchanged anchor", () => {
    const { applied } = createDrafts();
    completeValueDraftApply(1, 9, applied, updated);
    const remaining = getValueDraftSnapshot()["1:9"].drafts;
    expect(remaining).toHaveLength(1);
    expect(remaining[0]).toMatchObject({ text: "7", value: shiftedSecond, expectedSourceHash: updated.sourceHash, conflict: null });
    expect(remaining[0].originalSourceHash).toBe(initial.sourceHash);
    expect(remaining[0].originalValue).toEqual(second);
    reconcileValueDrafts(1, updated);
    expect(getValueDraftSnapshot()["1:9"].drafts[0].text).toBe("7");
  });

  it("refuses to rebase if the sibling value, position, path or returned file hash changed", () => {
    const { file, applied } = createDrafts();
    for (const current of [
      { ...updated, sourceHash: "unrelated-write" },
      { ...updated, values: [afterFirst, { ...shiftedSecond, rawValue: "4", displayValue: "4" }] },
      { ...updated, values: [afterFirst, { ...shiftedSecond, startByte: 24, endByte: 25 }] },
      { ...updated, values: [afterFirst, { ...shiftedSecond, path: "another.retries" }] }
    ]) {
      const remaining = reconcileValueDraftFile(file, current, applied).drafts;
      expect(remaining).toHaveLength(1);
      expect(remaining[0].text).toBe("7");
      expect(remaining[0].expectedSourceHash).toBe(initial.sourceHash);
      expect(remaining[0].conflict).not.toBeNull();
    }
  });

  it("ordinary reload does not silently adopt a new file hash even when field text looks unchanged", () => {
    const { file } = createDrafts();
    const reloaded = reconcileValueDraftFile(file, { ...initial, sourceHash: "external-edit" });
    expect(reloaded.drafts.map((draft) => draft.text)).toEqual(["long", "7"]);
    expect(reloaded.drafts.every((draft) => draft.conflict && draft.expectedSourceHash === initial.sourceHash)).toBe(true);
  });

  it("a failed post-apply reload clears only the saved draft and keeps the other text as a conflict", () => {
    const { applied } = createDrafts();
    completeValueDraftApply(1, 9, applied, null);
    const remaining = getValueDraftSnapshot()["1:9"].drafts;
    expect(remaining).toHaveLength(1);
    expect(remaining[0].text).toBe("7");
    expect(remaining[0].conflict).not.toBeNull();
  });

  it("does not merge overlapping or ambiguous anchors after an apply", () => {
    const { file, applied } = createDrafts();
    const overlapping: ValueDraftFile = { ...file, drafts: file.drafts.map((draft) => draft.value.id === second.id ? { ...draft, value: { ...second, startByte: 11, endByte: 12 } } : draft) };
    expect(reconcileValueDraftFile(overlapping, updated, applied).drafts[0].conflict).not.toBeNull();
    expect(reconcileValueDraftFile(file, { ...updated, values: [afterFirst, shiftedSecond, { ...shiftedSecond }] }, applied).drafts[0].conflict).not.toBeNull();
  });

  it("editing back to the current value removes only that active draft, never a preserved conflict", () => {
    createDrafts();
    reconcileValueDrafts(1, { ...initial, sourceHash: "external-edit" });
    const current = { ...initial, sourceHash: "external-edit" };
    setValueDraft(1, current, second, "9");
    setValueDraft(1, current, second, second.displayValue);
    expect(getValueDraftSnapshot()["1:9"].drafts.map((draft) => draft.text)).toEqual(["long", "7"]);
  });
});
