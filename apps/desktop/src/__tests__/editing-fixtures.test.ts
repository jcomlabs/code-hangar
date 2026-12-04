import { afterEach, describe, expect, it, vi } from "vitest";
import { createEditingFixtureApi, type EditingFixtureFile } from "../editingFixtures";
import type { EditableValueSet, ValueEditRequest } from "../types";
import { completeValueDraftApply, discardAllValueDrafts, getValueDraftSnapshot, setValueDraft } from "../valueDrafts";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
import { api } from "../api";

function fixture(body = '{"name":"ação","enabled":true,"count":2}', path = "config.json") {
  let current = body;
  const read = (nodeId: number): EditingFixtureFile => {
    if (nodeId !== 9) throw new Error("Unknown fixture node");
    return { nodeId, projectId: 4, path, body: current };
  };
  const engine = createEditingFixtureApi({ read, replace(nodeId, expected, next) {
    read(nodeId);
    if (current !== expected) throw new Error("Synthetic stale source");
    current = next;
  } });
  return { engine, body: () => current, externallyChange: (next: string) => { current = next; } };
}

function request(set: EditableValueSet, path: string, newValue: string): ValueEditRequest {
  const value = set.values.find((candidate) => candidate.path === path)!;
  return { valueId: value.id, expectedSourceHash: set.sourceHash, expectedRawValue: value.rawValue, newValue };
}

afterEach(() => {
  discardAllValueDrafts();
  invokeMock.mockReset();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("synthetic memory-only edit rehearsal", () => {
  it("reviews the actual before/after strings and marks its limits as synthetic", async () => {
    const file = fixture("# Before\n\nText ação\n", "README.md");
    const preview = await file.engine.fileEditPreview(9, "# After\n\nText ação\n", file.body());
    expect(preview).toMatchObject({ projectId: 4, addedLines: 1, removedLines: 1, diffTruncated: false });
    expect(preview.hunks[0].lines).toContainEqual({ kind: "removed", content: "# Before", oldLine: 1 });
    expect(preview.hunks[0].lines).toContainEqual({ kind: "added", content: "# After", newLine: 1 });
    expect(preview.beforeHash).toMatch(/^synthetic-sha256:[a-f\d]{64}$/u);
    expect(preview.validation.label).toContain("not backend validation");
    expect(file.body()).toBe("# Before\n\nText ação\n");
  });

  it("applies only the reviewed content and saves exact complete prior bytes", async () => {
    const file = fixture();
    const before = file.body();
    const after = `${before}\n`;
    const preview = await file.engine.fileEditPreview(9, after, before);
    await expect(file.engine.writeFileContent(9, after, "manual", before, preview.afterHash)).resolves.toBe(before);
    expect(file.body()).toBe(after);
    const history = await file.engine.editSnapshotsForNode(9);
    expect(history).toHaveLength(1);
    expect(history[0]).toMatchObject({ nodeId: 9, projectId: 4, origin: "manual", bytes: new TextEncoder().encode(before).length, blake3Before: preview.beforeHash, blake3After: preview.afterHash });
  });

  it("refuses a changed source, missing review and proposal different from the review", async () => {
    const file = fixture();
    const before = file.body();
    const after = `${before}\n`;
    const preview = await file.engine.fileEditPreview(9, after, before);
    await expect(file.engine.writeFileContent(9, after)).rejects.toThrow("requires the original");
    await expect(file.engine.writeFileContent(9, `${after}\n`, "manual", before, preview.afterHash)).rejects.toThrow("differs from the reviewed");
    file.externallyChange("external source");
    await expect(file.engine.fileEditPreview(9, after, before)).rejects.toThrow("changed since");
    await expect(file.engine.writeFileContent(9, after, "manual", before, preview.afterHash)).rejects.toThrow("changed since");
    expect(file.body()).toBe("external source");
    expect(await file.engine.editSnapshotsForNode(9)).toEqual([]);
  });

  it("closes concurrent apply races with a final synchronous CAS", async () => {
    const file = fixture("start", "README.md");
    const first = await file.engine.fileEditPreview(9, "first", "start");
    const second = await file.engine.fileEditPreview(9, "second", "start");
    const outcomes = await Promise.allSettled([
      file.engine.writeFileContent(9, "first", "manual", "start", first.afterHash),
      file.engine.writeFileContent(9, "second", "manual", "start", second.afterHash)
    ]);
    expect(outcomes.filter((outcome) => outcome.status === "fulfilled")).toHaveLength(1);
    expect(await file.engine.editSnapshotsForNode(9)).toHaveLength(1);
  });

  it("reports bounded partial diffs and refuses a truncated synthetic apply", async () => {
    const file = fixture("old", "README.md");
    const after = Array.from({ length: 450 }, (_, index) => `line ${index}`).join("\n");
    const preview = await file.engine.fileEditPreview(9, after, "old");
    expect(preview.diffTruncated).toBe(true);
    expect(preview.addedLines).toBe(450);
    expect(preview.hunks[0].lines.length).toBeLessThanOrEqual(400);
    await expect(file.engine.writeFileContent(9, after, "manual", "old", preview.afterHash)).rejects.toThrow("400 lines / 32 KB");
    expect(file.body()).toBe("old");
  });

  it("extracts JSON primitives with precise Unicode UTF-8 anchors and null excluded", async () => {
    const file = fixture(JSON.stringify({ ação: 'olá "quoted"', nested: { list: [3, false, null, "#ff00ff"] } }));
    const set = await file.engine.editableValues(9);
    expect(set.values.map((value) => value.kind)).toEqual(["string", "number", "boolean", "color"]);
    const bytes = new TextEncoder().encode(file.body());
    for (const value of set.values) {
      expect(new TextDecoder().decode(bytes.slice(value.startByte, value.endByte))).toBe(value.rawValue);
      expect(value.id).toBe(`json:${value.startByte}:${value.endByte}`);
    }
  });

  it("applies A and preserves B through the real draft-store anchor reconciliation", async () => {
    const file = fixture();
    const original = await file.engine.editableValues(9);
    const name = original.values.find((value) => value.path === "name")!;
    const enabled = original.values.find((value) => value.path === "enabled")!;
    setValueDraft(4, original, name, "a much longer string 🎈");
    setValueDraft(4, original, enabled, "false");
    const draft = getValueDraftSnapshot()["4:9"].drafts.find((item) => item.value.path === "name")!;
    const edit = request(original, "name", draft.text);
    const preview = await file.engine.previewValueEdit(9, edit);
    const result = await file.engine.applyValueEdit(9, edit, preview.afterHash);
    const updated = await file.engine.editableValues(9);
    completeValueDraftApply(4, 9, { draftKey: draft.key, beforeHash: original.sourceHash, afterHash: result.sourceHash, beforeValue: name, afterValue: result.value }, updated);
    const retained = getValueDraftSnapshot()["4:9"].drafts;
    expect(retained).toHaveLength(1);
    expect(retained[0]).toMatchObject({ text: "false", originalSourceHash: original.sourceHash, expectedSourceHash: updated.sourceHash, conflict: null });
    const second = request(updated, "enabled", retained[0].text);
    const secondReview = await file.engine.previewValueEdit(9, second);
    await file.engine.applyValueEdit(9, second, secondReview.afterHash);
    expect(JSON.parse(file.body())).toEqual({ name: "a much longer string 🎈", enabled: false, count: 2 });
  });

  it("rejects stale value hashes, replaced anchors, wrong types and unsupported formats", async () => {
    const file = fixture();
    const set = await file.engine.editableValues(9);
    const edit = request(set, "count", "3");
    await expect(file.engine.previewValueEdit(9, { ...edit, expectedRawValue: "99" })).rejects.toThrow("anchor changed");
    await expect(file.engine.previewValueEdit(9, { ...edit, valueId: "other" })).rejects.toThrow("anchor changed");
    await expect(file.engine.previewValueEdit(9, { ...edit, newValue: "true" })).rejects.toThrow("requires a number");
    file.externallyChange(`${file.body()}\n`);
    await expect(file.engine.previewValueEdit(9, edit)).rejects.toThrow("source changed");
    await expect(fixture("title = 1", "a.toml").engine.editableValues(9)).rejects.toThrow("JSON fixtures only");
    await expect(file.engine.editableValues(99)).rejects.toThrow("Unknown fixture");
  });

  it("restores the selected snapshot and preserves the text replaced by that restore", async () => {
    const file = fixture("old", "README.md");
    const review = await file.engine.fileEditPreview(9, "new", "old");
    await file.engine.writeFileContent(9, "new", "manual", "old", review.afterHash);
    const [version] = await file.engine.editSnapshotsForNode(9);
    const comparison = await file.engine.editSnapshotCompare(version.id);
    expect(comparison).toMatchObject({ nodeId: 9, alreadyCurrent: false, addedLines: 1, removedLines: 1 });
    const restore = await file.engine.editSnapshotRestore(version.id);
    expect(file.body()).toBe("old");
    expect(restore.message).toContain("No disk file changed");
    expect((await file.engine.editSnapshotCompare(version.id)).alreadyCurrent).toBe(true);
    await file.engine.editSnapshotRestore(restore.safetySnapshotId);
    expect(file.body()).toBe("new");
    await expect(file.engine.editSnapshotRestore(9999)).rejects.toThrow("not found");
  });

  it("keeps an external edit made after a restore comparison until its new text is reviewed", async () => {
    const file = fixture("first version", "README.md");
    const edit = await file.engine.fileEditPreview(9, "second version", file.body());
    await file.engine.writeFileContent(9, "second version", "manual", file.body(), edit.afterHash);
    const [version] = await file.engine.editSnapshotsForNode(9);
    const stale = await file.engine.editSnapshotCompare(version.id);
    file.externallyChange("someone else's edit");

    await expect(file.engine.editSnapshotRestore(version.id, stale.currentHash)).rejects.toThrow("changed since this comparison");
    expect(file.body()).toBe("someone else's edit");
    expect(await file.engine.editSnapshotsForNode(9)).toEqual([version]);
    const fresh = await file.engine.editSnapshotCompare(version.id);
    expect(fresh.currentHash).not.toBe(stale.currentHash);
    await file.engine.editSnapshotRestore(version.id, fresh.currentHash);
    expect(file.body()).toBe("first version");
  });

  it("supports immediate Undo only for an applied snapshot pair and refuses stale current text", async () => {
    const file = fixture("old", "README.md");
    const review = await file.engine.fileEditPreview(9, "new", "old");
    const original = await file.engine.writeFileContent(9, "new", "manual", "old", review.afterHash);
    await expect(file.engine.writeFileContent(9, "unreviewed replacement", "restore", "new")).rejects.toThrow("previously applied version pair");
    file.externallyChange("another edit");
    await expect(file.engine.writeFileContent(9, original, "restore", "new")).rejects.toThrow("changed since");
    file.externallyChange("new");
    await file.engine.writeFileContent(9, original, "restore", "new");
    expect(file.body()).toBe("old");
    expect((await file.engine.editSnapshotsForNode(9))[0].origin).toBe("restore");
  });
});

describe("editing fixture API boundary", () => {
  it("shares source preview overrides without modifying the index or protected nodes", async () => {
    vi.stubGlobal("window", { location: { search: "?acceptanceMutation=fixture" } });
    const before = (await api.filePreview(105, "source", false, undefined, 1)).source!;
    const next = before.replace("example-docs-project", "renamed only in memory");
    const review = await api.fileEditPreview(105, next, before);
    await api.writeFileContent(105, next, "manual", before, review.afterHash);
    expect((await api.filePreview(105, "source", false, undefined, 1)).source).toBe(next);
    const [version] = await api.editSnapshotsForNode(105);
    expect((await api.editableValues(105)).values[0].displayValue).toBe("renamed only in memory");
    await api.editSnapshotRestore(version.id);
    expect((await api.filePreview(105, "source", false, undefined, 1)).source).toBe(before);
    await expect(api.fileEditPreview(203, "{}", "{}")).rejects.toThrow("Protected or sensitive");
    await expect(api.editableValues(999999)).rejects.toThrow("existing fixture");
    expect(invokeMock).not.toHaveBeenCalled();
  });

  it("does not enable previews or applies outside exact dev-browser opt-in", async () => {
    vi.stubGlobal("window", { location: { search: "?acceptanceMutation=true" } });
    await expect(api.fileEditPreview(105, "{}")).rejects.toThrow("explicit development-browser");
    vi.stubGlobal("window", { location: { search: "?acceptanceMutation=fixture" } });
    vi.stubEnv("DEV", false);
    await expect(api.writeFileContent(105, "{}")).rejects.toThrow("explicit development-browser");
    await expect(api.editableValues(105)).rejects.toThrow("explicit development-browser");
  });

  it("never uses synthetic edits after a native missing-command or runtime error", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "?acceptanceMutation=fixture" } });
    invokeMock.mockImplementation((command: string) => Promise.reject(`Command ${command} not found`));
    await expect(api.fileEditPreview(105, "{}")).rejects.toThrow("explicit development-browser");
    await expect(api.writeFileContent(105, "{}")).rejects.toThrow("explicit development-browser");
    await expect(api.editSnapshotCompare(1)).rejects.toThrow("explicit development-browser");
    await expect(api.editSnapshotRestore(1)).rejects.toThrow("explicit development-browser");
    await expect(api.editSnapshotsForNode(105)).resolves.toEqual([]);
    invokeMock.mockRejectedValueOnce(new Error("Native permission denied"));
    await expect(api.editableValues(105)).rejects.toThrow("Native permission denied");
  });
});
