// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
const recoveryView = readFileSync(new URL("../views/RecoveryView.tsx", import.meta.url), "utf8");
const reviewDialog = readFileSync(new URL("../views/FinalRemoveReviewDialog.tsx", import.meta.url), "utf8");
const api = readFileSync(new URL("../api.ts", import.meta.url), "utf8");

describe("final cleanup frontend contract", () => {
  it("never arms a persistent global toggle in the primary journey", () => {
    expect(app).not.toContain("mutationSetFinalRemoveEnabled(");
    expect(app).not.toContain("mutationFinalRemoveEnabled(");
    expect(recoveryView).not.toContain("finalRemoveEnabled");
    expect(recoveryView).not.toContain("Final removal (irreversible)");
    expect(recoveryView).not.toContain("Turn on permanent delete");
    expect(recoveryView).toContain("Delete permanently from the recovery folder");
  });

  it("starts one batch from a preview-and-group-bound confirmation", () => {
    expect(app).toContain("review.preview.previewId");
    expect(app).toContain("review.preview.previewDigest");
    expect(app).toContain("selectedTopologyGroupIds");
    expect(app.match(/api\.mutationFinalRemoveConfirm\(/gu)).toHaveLength(1);
    expect(app.match(/api\.mutationFinalRemoveBatchStart\(/gu)).toHaveLength(1);
    expect(app).not.toContain("api.mutationFinalRemoveStart(");
  });

  it("proves the persisted journal is idle before offering a fresh preview", () => {
    const dashboardCall = app.indexOf("api.mutationRecoveryDashboard()");
    const previewCall = app.indexOf('api.mutationFinalRemovePreview({ kind: "allEligible" })');
    expect(dashboardCall).toBeGreaterThan(-1);
    expect(previewCall).toBeGreaterThan(dashboardCall);
    expect(app).toContain('recoveryState !== "idle"');
    expect(app).toContain('recoveryState === "idle"');
    expect(app).toContain("says nothing is running but still names a permanent delete");
    expect(app).toContain("isFinalRemovePhase");
    expect(app).toContain("preview.requiresElevation !== preview.objects.some");
    expect(app).toContain("Another permanent delete can't start until Code Hangar confirms nothing is running");
    expect(api).toContain('"mutation_recovery_dashboard"');
    expect(api).toContain("can't confirm whether a permanent delete is running or was interrupted");
    expect(api).toContain("another permanent delete can't start");
    expect(app).toContain("api.mutationFinalRemovePreview(scope)");
    expect(app).toContain('await refreshFinalRemovePreview() !== "ready"');
  });

  it("revalidates the backend object cap before confirmation", () => {
    expect(app).toContain("selectedObjectCount > review.preview.maxDeleteObjects");
    expect(app).toContain("Too many items: this list has");
    expect(reviewDialog).toContain("selection.capacityExceeded");
    expect(reviewDialog).toContain("Nothing can be deleted from this list");
  });

  it("keeps topology validation linear and locks ambiguous batch-start responses", () => {
    expect(app).toContain("heldFinalRemoveMembersByTopology");
    expect(app).toContain("const heldMembersByTopology = heldFinalRemoveMembersByTopology(review.preview.objects)");
    const invoked = app.indexOf("batchStartInvoked = true");
    const started = app.indexOf("await api.mutationFinalRemoveBatchStart");
    expect(invoked).toBeGreaterThan(-1);
    expect(started).toBeGreaterThan(invoked);
    expect(app).toContain("assertFinalRemoveBatchStatus(status, started.batchId)");
    expect(app).toContain("sent a final result while it was still running");
    expect(app).toContain("isExplicitlyEligibleFinalRemoveObject");
    expect(app).toContain("result.deletedObjects + result.keptObjects + result.failedObjects !== result.requestedObjects");
  });

  it("keeps persisted work operable without falsely enabling another batch", () => {
    expect(recoveryView).toContain("onStopFinalRemoveBatch");
    expect(recoveryView).toContain("Check and stop this delete");
    expect(reviewDialog).toContain('"Starting…"');
    expect(reviewDialog).toContain('tabIndex={-1}');
    expect(app).toContain("refreshOutcome === \"journalBlocked\"");
    expect(app).toContain("Keep the last backend-reported phase");
    expect(app).not.toContain('{ ...current, phase: "interrupted" }');
    expect(app).toContain("prevents duplicate history/preview refreshes");
  });

  it("keeps the legacy command only for compatibility and refuses it as a fallback", () => {
    expect(api).toContain('"mutation_final_remove_start"');
    expect(api).toContain('"mutation_final_remove_batch_start"');
    // Same claim in plain words: files already in the recovery folder stay restorable.
    expect(api).toContain("Files in the recovery folder can still be restored");
    expect(app).toContain("won't try an older, less safe way to delete instead");
    expect(recoveryView).toContain("try an older, less safe way to delete instead");
  });

  it("uses a labelled structured dialog and tells the truth about retained archives", () => {
    expect(reviewDialog).toContain('aria-labelledby="final-remove-review-title"');
    expect(reviewDialog).toContain('aria-describedby="final-remove-review-description"');
    expect(reviewDialog).toContain("Safety archives are kept");
    expect(reviewDialog).toContain("Stop after the current group of files");
    expect(reviewDialog).toContain("stoppingAfterCurrentTopologyGroup");
    expect(reviewDialog).toContain("won't start on any more files");
    expect(reviewDialog).toContain("Folders that stay in the recovery folder");
  });
});
