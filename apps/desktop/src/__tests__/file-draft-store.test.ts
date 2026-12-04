import { beforeEach, describe, expect, it, vi } from "vitest";
import { confirmFileDraftDiscard, dispatchFileDraft, getFileDraftSnapshot, subscribeFileDrafts } from "../fileDraftStore";
import { setEditClosing } from "../editLifecycle";

const file = { nodeId: 71, projectId: 8, displayName: "README.md", baseline: "Original" };
const key = "8:71";
beforeEach(() => { setEditClosing(false); dispatchFileDraft({ type: "discard-all" }); });

describe("file drafts outside the render-error boundary", () => {
  it("keeps text when discard is cancelled and removes only the confirmed draft", async () => {
    dispatchFileDraft({ type: "open", file });
    dispatchFileDraft({ type: "change", key, text: "Keep me" });
    dispatchFileDraft({ type: "open", file: { ...file, nodeId: 72 } });
    const candidate = getFileDraftSnapshot()[key];
    expect(await confirmFileDraftDiscard(key, async () => false)).toBe("cancelled");
    expect(getFileDraftSnapshot()[key]).toBe(candidate);
    expect(await confirmFileDraftDiscard(key, async () => true)).toBe("discarded");
    expect(getFileDraftSnapshot()[key]).toBeUndefined();
    expect(getFileDraftSnapshot()["8:72"]).toBeDefined();
  });

  it("does not discard text changed while confirmation was pending", async () => {
    dispatchFileDraft({ type: "open", file });
    dispatchFileDraft({ type: "change", key, text: "Earlier" });
    expect(await confirmFileDraftDiscard(key, async () => {
      dispatchFileDraft({ type: "change", key, text: "Newer" });
      return true;
    })).toBe("changed");
    expect(getFileDraftSnapshot()[key].text).toBe("Newer");
  });

  it("skips missing or unchanged drafts and keeps text if confirmation fails", async () => {
    const confirm = vi.fn(async () => true);
    expect(await confirmFileDraftDiscard(key, confirm)).toBe("missing");
    dispatchFileDraft({ type: "open", file });
    expect(await confirmFileDraftDiscard(key, confirm)).toBe("missing");
    expect(confirm).not.toHaveBeenCalled();
    dispatchFileDraft({ type: "change", key, text: "Keep me" });
    await expect(confirmFileDraftDiscard(key, async () => { throw new Error("Dialog unavailable"); })).rejects.toThrow("Dialog unavailable");
    expect(getFileDraftSnapshot()[key].text).toBe("Keep me");
  });

  it("keeps drafts when App unsubscribes and allows a remount to read the same original baseline", () => {
    const firstRender = vi.fn();
    const unmount = subscribeFileDrafts(firstRender);
    dispatchFileDraft({ type: "open", file });
    dispatchFileDraft({ type: "change", key, text: "My draft" });
    unmount();
    expect(getFileDraftSnapshot()[key]).toMatchObject({ baseline: "Original", text: "My draft" });
    dispatchFileDraft({ type: "open", file: { ...file, baseline: "Changed on disk" } });
    expect(getFileDraftSnapshot()[key]).toMatchObject({ baseline: "Original", text: "My draft" });
    expect(firstRender).toHaveBeenCalledTimes(2);
  });

  it("accepts a completed in-flight apply after the editor unmounts without discarding newer text", () => {
    const unmount = subscribeFileDrafts(() => undefined);
    dispatchFileDraft({ type: "open", file });
    dispatchFileDraft({ type: "change", key, text: "Newer text" });
    unmount();
    dispatchFileDraft({ type: "applied", key, text: "Submitted text" });
    expect(getFileDraftSnapshot()[key]).toMatchObject({ baseline: "Submitted text", text: "Newer text" });
  });

  it("freezes new input during a close decision but lets already-started writes settle", () => {
    dispatchFileDraft({ type: "open", file });
    setEditClosing(true);
    dispatchFileDraft({ type: "change", key, text: "Too late" });
    expect(getFileDraftSnapshot()[key].text).toBe("Original");
    dispatchFileDraft({ type: "applied", key, text: "Already submitted" });
    expect(getFileDraftSnapshot()[key].baseline).toBe("Already submitted");
  });
});
