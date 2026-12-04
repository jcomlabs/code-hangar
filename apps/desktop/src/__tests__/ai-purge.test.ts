import { describe, expect, it } from "vitest";
import { fixtureApi } from "../fixtures";
import { finalRemoveReviewSelection } from "../views/FinalRemoveReviewDialog";
import { AI_PURGE_DANGER_FIRST, AI_PURGE_DANGER_SECOND, isAiPurgeRequest } from "../views/AiPurgeCard";

describe("permanent deletes AI apps ask for", () => {
  it("are told apart from other requests by their action, and only for app actions", () => {
    expect(isAiPurgeRequest({ kind: "ai_action", detail: "Code Hangar action: mutation_final_remove_start" })).toBe(true);
    expect(isAiPurgeRequest({ kind: "ai_action", detail: "Code Hangar action: mutation_delete_backup_start" })).toBe(true);
    expect(isAiPurgeRequest({ kind: "ai_action", detail: "Code Hangar action: mutation_backup_start" })).toBe(false);
    expect(isAiPurgeRequest({ kind: "ai_delete", detail: "mutation_final_remove_start" })).toBe(false);
  });

  it("review only the asked-for items, with whatever must go together with them", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "allEligible" });
    const all = finalRemoveReviewSelection(preview, { kind: "allEligible" });
    const held = preview.objects.filter((object) => object.lifecycle === "held");
    const asked = held[0];
    const only = finalRemoveReviewSelection(preview, { kind: "allEligible" }, [asked.entryId]);
    const together = new Set(held.filter((object) => object.topologyGroupId === asked.topologyGroupId).map((object) => object.entryId));
    expect(only.objects.every((object) => together.has(object.entryId))).toBe(true);
    expect(only.objects.length).toBeLessThanOrEqual(all.objects.length);
    expect(only.selectedTopologyGroupIds.every((id) => id === asked.topologyGroupId)).toBe(true);
    // Nothing asked for: nothing selected.
    expect(finalRemoveReviewSelection(preview, { kind: "allEligible" }, []).deleteObjects).toBe(0);
  });

  it("the dangerous setting says so, asks each time, and recommends against it", () => {
    expect(AI_PURGE_DANGER_FIRST).toContain("DANGEROUS");
    expect(AI_PURGE_DANGER_FIRST).toContain("Windows asks you at once");
    expect(AI_PURGE_DANGER_FIRST).toContain("recommends leaving this off");
    expect(AI_PURGE_DANGER_SECOND).toContain("backup");
  });
});
