import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { fixtureApi } from "../fixtures";
import { formatBytes } from "../ui";
import {
  FinalRemoveReviewDialog,
  finalRemovePhaseLabel,
  finalRemoveReasonLabel,
  finalRemoveReasonNextStep,
  finalRemoveResultSummary,
  finalRemoveReviewSelection,
  finalRemovePage,
  finalRemoveVisibleCopies,
  finalRemovePreviewIsExpired,
  formatSignedBytes
} from "../views/FinalRemoveReviewDialog";

describe("final cleanup review dialog", () => {
  it("selects eligible topology groups while keeping unsupported subtrees", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "allEligible" });
    expect(preview.previewDigest).toMatch(/^v2:[0-9a-f]{64}$/u);
    const selection = finalRemoveReviewSelection(preview, { kind: "project", groupId: "fixture-markdown-project" });

    expect(selection.selectedTopologyGroupIds).toEqual([
      "fixture-topology-readme",
      "fixture-topology-context"
    ]);
    expect(selection).toMatchObject({
      readyObjects: 1,
      needsArchiveV2Objects: 1,
      blockedObjects: 1,
      blockedSubtrees: 1,
      deleteObjects: 2,
      capacityBlockedObjects: 0,
      capacityLimit: 3,
      capacityExceeded: false,
      capacityOverflow: 0
    });
    expect(selection.selectedTopologyGroupIds).not.toContain("fixture-topology-reparse");
    expect(selection.objectsToDelete.map((object) => object.entryId)).toEqual([101, 102]);
  });

  it("fails a whole topology group closed when one held member is blocked", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    const adversarialPreview = {
      ...preview,
      objects: preview.objects.map((object) => object.entryId === 103
        ? { ...object, topologyGroupId: "fixture-topology-readme" }
        : object)
    };
    const selection = finalRemoveReviewSelection(adversarialPreview, { kind: "project", groupId: "fixture-markdown-project" });
    expect(selection.selectedTopologyGroupIds).not.toContain("fixture-topology-readme");
    expect(selection.selectedTopologyGroupIds).toEqual(["fixture-topology-context"]);
    expect(selection.readyObjects).toBe(0);
    expect(selection.needsArchiveV2Objects).toBe(1);
    expect(selection.blockedObjects).toBe(2);
  });

  it("renders one structured confirmation with volume truth and explicit archive retention", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "allEligible" });
    const html = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview,
      scope: { kind: "allEligible" },
      busy: false,
      progress: null,
      result: null,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    }));

    expect(html).toContain('role="dialog"');
    expect(html).toContain('aria-labelledby="final-remove-review-title"');
    expect(html).toContain('aria-describedby="final-remove-review-description"');
    expect(html).toContain("Safety archives are kept");
    expect(html).toContain("This can&#x27;t be undone in Code Hangar. Safety archives and your backup are kept.");
    expect(html).toContain("Windows will ask for permission once");
    expect(html).toContain("Saying no deletes nothing");
    expect(html).toContain("What this would change on each drive");
    expect(html).toContain("Folders that stay in the recovery folder");
    expect(html).toContain("I understand 3 items will be deleted from");
    expect(html).toContain("2 items that must stay, and all safety archives, are kept.");
    expect(html).toContain("Delete 3 items permanently");
    expect(html).toContain("Copies selected for permanent delete");
    expect(html).toContain("Projects with copies that can be deleted now");
    expect(html).toContain("Copies selected for permanent delete");
    expect(html).toContain("Example docs project: README.md");
    expect(html).toContain("Example Git project");
    expect(html).toContain("Find a copy in the reviewed list");
    expect(html.match(/data-dialog-initial-focus/g)).toHaveLength(1);
    const header = html.slice(html.indexOf("<header"), html.indexOf("</header>"));
    expect(header).toContain("data-dialog-initial-focus");
    expect(header).toContain('aria-label="Cancel permanent delete"');
    expect(header).toContain("Delete permanently: 3 items from 2 projects?");
    expect(html).not.toContain("enable final removal");
    expect(html).not.toContain("Turn on permanent delete");
    const controls = [...html.matchAll(/<(button|summary)\b[^>]*>/g)].map((match) => match[0]);
    expect(controls.length).toBeGreaterThan(3);
    for (const tag of controls) expect(tag).toMatch(/data-help="[^"]{20,}"/);
    expect(html).toMatch(/<label class="confirm-action-acknowledge final-remove-acknowledge" data-help="[^"]{20,}"><input type="checkbox"/);
  });

  it("lets long reviews reach every eligible copy without rendering them all at once", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    const source = preview.objects[0];
    const objects = Array.from({ length: 205 }, (_, index) => ({
      ...source,
      entryId: 10_000 + index,
      relativePath: `nested\\copy-${index}.md`
    }));
    const first = finalRemoveVisibleCopies(objects, preview.projects, "", 0);
    const last = finalRemoveVisibleCopies(objects, preview.projects, "", 2);
    expect(first).toMatchObject({ matches: 205, page: 0, pageCount: 3, first: 0 });
    expect(first.objects).toHaveLength(100);
    expect(last).toMatchObject({ matches: 205, page: 2, pageCount: 3, first: 200 });
    expect(last.objects.map((object) => object.relativePath)).toContain("nested\\copy-204.md");
    expect(finalRemoveVisibleCopies(objects, preview.projects, "copy-204", 0).objects).toHaveLength(1);
    expect(finalRemoveVisibleCopies(objects, preview.projects, "Example docs project", 0).matches).toBe(205);
    const html = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview: { ...preview, objects, maxDeleteObjects: objects.length },
      scope: { kind: "project", groupId: "fixture-markdown-project" },
      busy: false,
      progress: null,
      result: null,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    }));
    expect(html).toContain("nested\\copy-99.md");
    expect(html).not.toContain("nested\\copy-100.md");
    expect(html).toContain("Page 1 of 3");
    expect(html).toContain("205 items can be deleted now from this project");
  });

  it("pages eligible and result projects, excluding projects with no selected copies", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    const projectTemplate = preview.projects[0];
    const objectTemplate = preview.objects.find((object) => object.eligibility === "ready");
    if (!projectTemplate || !objectTemplate) throw new Error("The fixture needs a ready copy and project");
    const projects = Array.from({ length: 205 }, (_, index) => ({
      ...projectTemplate,
      groupId: `eligible-${index}`,
      projectName: `Eligible project ${String(index).padStart(3, "0")}`,
      originalRoot: `C:\\projects\\eligible-${index}`,
      blockedSubtrees: []
    }));
    const objects = projects.map((project, index) => ({
      ...objectTemplate,
      entryId: 10_000 + index,
      groupId: project.groupId,
      topologyGroupId: `topology-${index}`,
      relativePath: `copy-${index}.md`
    }));
    const blockedProject = { ...projectTemplate, groupId: "blocked-only", projectName: "Blocked only project", blockedSubtrees: [] };
    const blockedObject = {
      ...objectTemplate,
      entryId: 20_000,
      groupId: blockedProject.groupId,
      topologyGroupId: "blocked-topology",
      eligibility: "blocked" as const,
      reasonCode: "locked" as const,
      reason: "In use by another program"
    };
    const largePreview = {
      ...preview,
      projects: [...projects, blockedProject],
      objects: [...objects, blockedObject],
      eligibleTopologyGroupIds: objects.map((object) => object.topologyGroupId),
      maxDeleteObjects: objects.length
    };
    const selection = finalRemoveReviewSelection(largePreview, { kind: "allEligible" });
    const selectedIds = new Set(selection.objectsToDelete.map((object) => object.groupId));
    const selectedProjects = selection.projects.filter((project) => selectedIds.has(project.groupId));
    expect(selection.deleteObjects).toBe(205);
    expect(selectedProjects).toHaveLength(205);
    expect(selectedProjects.some((project) => project.groupId === "blocked-only")).toBe(false);
    expect(finalRemovePage(selectedProjects, 0).items).toHaveLength(100);
    expect(finalRemovePage(selectedProjects, 2).items.map((project) => project.projectName)).toContain("Eligible project 204");
    const props = {
      preview: largePreview,
      scope: { kind: "allEligible" as const },
      busy: false,
      progress: null,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    };
    const reviewHtml = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, { ...props, result: null }));
    expect(reviewHtml).toContain("205 items across 205 projects");
    expect(reviewHtml).toContain("Showing 1–100 of 205 projects with copies that can be deleted now");
    expect(reviewHtml).toContain("Review project pages");
    expect(reviewHtml).toContain("Eligible project 099");
    expect(reviewHtml).not.toContain("Eligible project 100");
    expect(reviewHtml).not.toContain("Blocked only project");

    const resultHtml = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      ...props,
      result: {
        batchId: "large-result",
        status: "completed",
        requestedObjects: objects.length,
        deletedObjects: objects.length,
        keptObjects: 0,
        failedObjects: 0,
        projects: projects.map((project) => ({ groupId: project.groupId, deleted: 1, kept: 0, failed: 0 })),
        volumes: [],
        items: [],
        archiveRetained: true
      }
    }));
    expect(resultHtml).toContain("Showing 1–100 of 205 projects");
    expect(resultHtml).toContain("Result project pages");
    expect(resultHtml).toContain("Eligible project 099");
    expect(resultHtml).not.toContain("Eligible project 100");
  });

  it("disarms expired or consumed reviews and directs the person to a fresh check", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    expect(finalRemovePreviewIsExpired("invalid", 100)).toBe(true);
    expect(finalRemovePreviewIsExpired("2026-10-03T10:00:00Z", Date.parse("2026-10-03T10:00:00Z"))).toBe(true);
    expect(finalRemovePreviewIsExpired("2026-10-03T10:01:00Z", Date.parse("2026-10-03T10:00:00Z"))).toBe(false);
    const props = {
      preview,
      scope: { kind: "project" as const, groupId: "fixture-markdown-project" },
      busy: false,
      progress: null,
      result: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    };
    for (const extra of [
      { preview: { ...preview, expiresAt: "2020-01-01T00:00:00Z" }, error: null },
      { preview, error: "This permanent-delete check is more than 5 minutes old or was already used, so nothing was deleted. Press Check again." },
      { preview, error: "final removal confirmation is invalid or expired" }
    ]) {
      const html = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, { ...props, ...extra }));
      expect(html).toContain("This review can no longer be used");
      expect(html).toContain("press Refresh in Recovery");
      expect(html).toContain('type="checkbox" disabled=""');
      expect(html).toContain('class="danger-button" disabled=""');
    }
  });

  it("says plainly that a safety-archive failure deleted nothing, with drive letters (native D4)", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "allEligible" });
    const entryIds = preview.objects.slice(0, 3).map((object) => object.entryId);
    const rawError = "object archive io failed: Access is denied. (os error 5)";
    const html = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview,
      scope: { kind: "allEligible" },
      busy: false,
      progress: null,
      result: {
        batchId: "d4",
        status: "failed",
        requestedObjects: 3,
        deletedObjects: 0,
        keptObjects: 3,
        failedObjects: 0,
        projects: [],
        volumes: [{
          volumeId: "3930149128",
          label: "C:",
          alreadyFreedFromSourceBytes: 0,
          heldAllocatedBytes: 3_000,
          projectedReleaseBytes: 0,
          archiveRetainedAllocatedBytes: 0,
          quality: "estimated"
        }],
        items: entryIds.map((entryId) => ({ entryId, state: "kept" as const, reasonCode: "archiveFailed" as const, error: rawError })),
        archiveRetained: true
      },
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    }));
    expect(html).toContain("Nothing was deleted. All 3 items are still in the recovery folder");
    expect(html).toContain("Kept in the recovery folder: Code Hangar couldn&#x27;t make or check the safety archive, so this item wasn&#x27;t deleted");
    expect(html).not.toMatch(/earlier permanent delete/i);
    expect(html).not.toContain("0 items were deleted");
    // The raw OS text stays available under Technical details only.
    expect(html).toContain("Access is denied. (os error 5)");
    expect(html).toContain("<th scope=\"row\">C:");
    expect(html).not.toContain("3930149128");
  });

  it("renders a partial result as deleted plus remaining, never as all-or-nothing success", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "allEligible" });
    const confirmation = await fixtureApi.mutationFinalRemoveConfirm(
      preview.previewId,
      preview.previewDigest,
      preview.eligibleTopologyGroupIds
    );
    const started = await fixtureApi.mutationFinalRemoveBatchStart({
      previewId: preview.previewId,
      previewDigest: preview.previewDigest,
      selectedTopologyGroupIds: preview.eligibleTopologyGroupIds,
      confirmationToken: confirmation.token
    });
    const status = await fixtureApi.mutationFinalRemoveBatchStatus(started.jobId);
    expect(status.result?.status).toBe("partial");
    expect(status.result?.archiveRetained).toBe(true);

    const html = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview,
      scope: { kind: "allEligible" },
      busy: false,
      progress: status.progress,
      result: status.result ?? null,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    }));
    expect(html).toContain("Permanent delete partly done");
    expect(html).not.toContain("Permanent delete finished");
    expect(html).toContain("Safety archives were kept");
    expect(html).toContain("Items still in the recovery folder or needing a look");
    expect(html).toContain("Synthetic fixture failure");
    expect(html).toContain("Result by project");
    expect(html).toContain("Example Git project");
    expect(html).toContain("build\\old-output.bin");
    expect(html).toContain("Freed from the recovery folder");
    expect(html).toContain("Free space changed by");
    // Sizes read as Windows Explorer shows them (1 KB = 1,024 bytes).
    expect(html).toContain("+12.0 KB");
    expect(html).toContain(`+${formatBytes(12_288)}`);
    expect(html).not.toMatch(/\b(KiB|MiB|GiB)\b/);
    expect(html).toContain("Projects (D:)");
    expect(html).toContain("<td>0 B</td>");
  });

  it("offers cancellation before deletion and stops only at an atomic object/group boundary", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    const baseProps = {
      preview,
      scope: { kind: "project" as const, groupId: "fixture-markdown-project" },
      busy: true,
      result: null,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    };
    const preparing = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      ...baseProps,
      progress: { batchId: "batch", phase: "roundtrip", total: 2, completed: 0 }
    }));
    expect(preparing).toContain("Cancel the safety archive step");
    expect(preparing).toContain("Nothing has been deleted yet, so cancelling now deletes nothing");
    expect(preparing).toContain("the result lists exactly what was deleted");
    expect(preparing).not.toContain("Stop after the current group of files");

    const submitting = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      ...baseProps,
      canStop: false,
      progress: { batchId: "pending", phase: "waitingForUac", total: 2, completed: 0 }
    }));
    expect(submitting).toContain(">Starting…</button>");
    expect(submitting).toContain("Starting… you can stop it in a moment. No other permanent delete can start meanwhile.");
    expect(submitting).toContain('role="dialog" tabindex="-1"');
    expect(submitting).not.toContain("Cancel the safety archive step");

    const deleting = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      ...baseProps,
      progress: { batchId: "batch", phase: "deleting", total: 2, completed: 1 }
    }));
    expect(deleting).toContain("Stop after the current group of files");
    expect(deleting).toContain("Items already deleted can&#x27;t come back");
    expect(deleting).toContain("Stop finishes only the current group of files, which must go together");

    const disposingParents = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      ...baseProps,
      progress: { batchId: "batch", phase: "parentDisposition", total: 2, completed: 0 }
    }));
    expect(disposingParents).toContain("Updating the folders that hold these items");
    expect(disposingParents).toContain("Stop after the current group of files");

    const stopping = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      ...baseProps,
      progress: { batchId: "batch", phase: "stoppingAfterCurrentTopologyGroup", total: 2, completed: 1 }
    }));
    expect(stopping).toContain(">Stop requested…</button>");
    expect(stopping).toContain("Code Hangar won&#x27;t start on any more files");
    expect(stopping).toContain("It finishes only the files it&#x27;s deleting right now");
    expect(stopping).toContain("disabled");
  });

  it("blocks confirmation when the selected objects exceed the backend-provided capacity", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "allEligible" });
    const capacityPreview = {
      ...preview,
      maxDeleteObjects: 2,
      objects: preview.objects.map((object) => object.entryId === 103
        ? {
            ...object,
            reasonCode: "capacityBlocked" as const,
            reason: "The verified transport cannot carry this object in the current batch.",
            remediation: "Choose a smaller verified project batch."
          }
        : object)
    };
    const selection = finalRemoveReviewSelection(capacityPreview, { kind: "allEligible" });
    expect(selection).toMatchObject({
      deleteObjects: 3,
      capacityBlockedObjects: 1,
      capacityLimit: 2,
      capacityExceeded: true,
      capacityOverflow: 1
    });

    const html = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview: capacityPreview,
      scope: { kind: "allEligible" },
      busy: false,
      progress: null,
      result: null,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    }));
    expect(html).toContain("Too many items for one permanent delete");
    expect(html).toContain("1 item is over the limit");
    expect(html).toContain("The limit is 2 items at a time");
    expect(html).toContain("Nothing can be deleted from this list");
    expect(html).toContain("Why these items must stay");
    expect(html).toContain("Over the limit for one permanent delete");
    expect(html).toContain("Delete one project at a time.");
    expect(html).toContain("Choose a smaller verified project batch");
    expect(html).toContain('type="checkbox" disabled=""');
    expect(html).toContain('class="danger-button" disabled=""');
  });

  it("keeps an all-capacity-blocked preview reviewable with zero projected deletion", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    const blockedPreview = {
      ...preview,
      eligibleTopologyGroupIds: [],
      blockedObjects: preview.objects.length,
      objects: preview.objects.map((object) => ({
        ...object,
        eligibility: "blocked" as const,
        reasonCode: "capacityBlocked" as const,
        reason: "The current verified transport is full.",
        remediation: "Split the selection into a smaller verified preview."
      }))
    };
    const html = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview: blockedPreview,
      scope: { kind: "project", groupId: "fixture-markdown-project" },
      busy: false,
      progress: null,
      result: null,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    }));
    expect(html).toContain("so nothing can be deleted from it and Windows won&#x27;t ask for permission");
    expect(html).toContain("3 items are over the limit");
    expect(html).toContain("The limit is 2 items at a time");
    expect(html).toContain("Over the limit for one permanent delete");
    expect(html).toContain("Split the selection into a smaller verified preview");
    expect(html).toContain("What this would change on each drive");
    expect(html).toContain("There&#x27;s nothing to confirm");
    expect(html).toContain(">Nothing to delete</button>");
    expect(html).not.toContain("Delete 0");
    expect(html).not.toContain("I understand 0 items");
    expect(html).toContain('class="danger-button" disabled=""');
  });

  it("keeps signed observed free-space deltas and unresolved disposition states visible", async () => {
    expect(formatSignedBytes(-1_024)).toBe("−1.0 KB");
    expect(formatSignedBytes(2_048)).toBe("+2.0 KB");
    expect(formatSignedBytes(Number.NaN)).toBe("Not known yet");
    expect(formatSignedBytes(-1_024)).toBe(`−${formatBytes(1_024)}`);
    expect(formatSignedBytes(2_048)).toBe(`+${formatBytes(2_048)}`);

    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    const result = {
      batchId: "batch-unresolved",
      status: "interrupted" as const,
      requestedObjects: 1,
      deletedObjects: 0,
      keptObjects: 1,
      failedObjects: 0,
      projects: [{ groupId: "fixture-markdown-project", deleted: 0, kept: 1, failed: 0 }],
      volumes: [{ ...preview.volumes[0], projectedReleaseBytes: 0, observedDeltaBytes: -1_024 }],
      items: [{ entryId: 101, state: "deleteIntent" as const, reasonCode: "archiveVerified" as const }],
      archiveRetained: true as const
    };
    const html = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview,
      scope: { kind: "project", groupId: "fixture-markdown-project" },
      busy: false,
      progress: { batchId: result.batchId, phase: "interrupted", total: 1, completed: 0 },
      result,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    }));
    expect(html).toContain("Example docs project: README.md");
    expect(html).toContain("Delete was started; checking whether it finished");
    expect(html).toContain("Safety archive checked");
    expect(html).toContain("−1.0 KB");
  });

  it("clamps progressbar values defensively when rendering an invalid raw count", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    const html = renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview,
      scope: { kind: "project", groupId: "fixture-markdown-project" },
      busy: true,
      progress: { batchId: "batch", phase: "deleting", total: 2, completed: 99 },
      result: null,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined
    }));
    expect(html).toContain('aria-valuemax="2"');
    expect(html).toContain('aria-valuenow="2"');
  });

  it("keeps reason codes stable and human-readable", () => {
    expect(finalRemoveReasonLabel("externalHardlink")).toContain("outside this delete");
    expect(finalRemoveReasonLabel("insufficientSpace")).toContain("Not enough free space");
    expect(finalRemoveReasonLabel("permissionDenied")).toContain("Windows denied");
    expect(finalRemoveReasonLabel("helperUnsigned")).toContain("release check file is missing or damaged");
    expect(finalRemoveReasonLabel("helperUntrusted")).toContain("this version's own");
    // A self-signed build is accepted, so no label blames an untrusted or unsigned publisher.
    for (const reason of ["helperUnsigned", "helperUntrusted", "releaseManifestMismatch"] as const) {
      expect(finalRemoveReasonLabel(reason)).not.toMatch(/isn't (trusted|signed)/);
    }
    expect(finalRemoveReasonLabel("releaseManifestMismatch")).toContain("doesn't match this version");
    expect(finalRemoveReasonLabel("uacCancelled")).toContain("so nothing was deleted");
    expect(finalRemoveReasonLabel("capacityBlocked")).toContain("Over the limit");
    expect(finalRemoveReasonLabel("archiveFailed")).toContain("safety archive, so this item wasn't deleted");
    expect(finalRemoveReasonLabel("helperFailed")).toContain("so this item wasn't deleted");
    for (const reason of ["archiveFailed", "helperFailed", "interrupted"] as const) {
      // A failure in this delete is never blamed on an "earlier" one.
      expect(finalRemoveReasonLabel(reason)).not.toMatch(/earlier/i);
      expect(finalRemoveReasonNextStep(reason)).toBe("Press Refresh in Recovery, then try again.");
    }
    for (const reason of ["helperUnsigned", "helperUntrusted", "releaseManifestMismatch"] as const) {
      expect(finalRemoveReasonNextStep(reason)).toBe("Reinstall Code Hangar, then try again.");
    }
    expect(finalRemoveReasonNextStep("unsupportedReparse")).toBe("It stays in the recovery folder.");
    // A run that stopped before an item says so, and that its file wasn't touched.
    expect(finalRemoveReasonLabel("notReached")).toContain("stopped before it got to this item");
    expect(finalRemoveReasonLabel("notReached")).toContain("The file wasn't touched");
    expect(finalRemoveReasonNextStep("notReached")).toBe("Press Refresh in Recovery, then try again.");
    // Reached but not finished: it says what is known (the file wasn't touched), never
    // that Code Hangar couldn't confirm what happened.
    expect(finalRemoveReasonLabel("answeredNotFinished")).toContain("got to this item but couldn't finish with it");
    expect(finalRemoveReasonLabel("answeredNotFinished")).toContain("The file wasn't touched");
    expect(finalRemoveReasonLabel("answeredNotFinished")).not.toMatch(/confirm what happened/);
    expect(finalRemoveReasonNextStep("answeredNotFinished")).toBe("Press Refresh in Recovery, then try again.");
    expect(finalRemoveReasonLabel("descendantKept")).toContain("inside this folder stayed");
    expect(finalRemoveReasonNextStep("descendantKept")).toBe("Sort out what's inside it, then press Refresh in Recovery.");
    // One item's own problem is never turned into an install problem for the others.
    for (const reason of ["notReached", "answeredNotFinished", "identityChanged", "descendantKept", "locked", "helperFailed"] as const) {
      expect(finalRemoveReasonLabel(reason)).not.toMatch(/reinstall/i);
      expect(finalRemoveReasonNextStep(reason)).not.toMatch(/reinstall/i);
    }
    // Every progress step has its own name: none is blank (a new phase without a case returns
    // undefined) and no two steps share one. recovery-view.test.ts pins what the Recovery page shows.
    const phases = ["waitingForUac", "verifyingArchives", "roundtrip", "parentDisposition", "deleting", "cleaningDirs", "stoppingAfterCurrentTopologyGroup", "finished", "interrupted"] as const;
    const labels = phases.map((phase) => finalRemovePhaseLabel(phase));
    for (const label of labels) {
      expect(typeof label).toBe("string");
      expect(label.trim()).not.toBe("");
    }
    expect(new Set(labels).size).toBe(phases.length);
    expect(finalRemoveResultSummary({
      batchId: "cancelled",
      status: "cancelled",
      requestedObjects: 2,
      deletedObjects: 0,
      keptObjects: 2,
      failedObjects: 0,
      projects: [],
      volumes: [],
      items: [],
      archiveRetained: true
    })).toContain("safety archives were kept");
  });
});

describe("final cleanup review dialog second opinion slot", () => {
  async function renderWith(secondOpinion: unknown, previewOverride?: (preview: Awaited<ReturnType<typeof fixtureApi.mutationFinalRemovePreview>>) => Awaited<ReturnType<typeof fixtureApi.mutationFinalRemovePreview>>) {
    const base = await fixtureApi.mutationFinalRemovePreview({ kind: "allEligible" });
    const preview = previewOverride ? previewOverride(base) : base;
    return renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview,
      scope: { kind: "allEligible" },
      busy: false,
      progress: null,
      result: null,
      error: null,
      onCancel: () => undefined,
      onConfirm: () => undefined,
      onStop: () => undefined,
      ...(secondOpinion === undefined ? {} : { secondOpinion: secondOpinion as never })
    }));
  }
  const slotBlock = /<div class="final-remove-second-opinion">[\s\S]*?<\/p><\/div>/u;

  it("renders the slot above the acknowledgement only when the host passes something", async () => {
    const withSlot = await renderWith(createElement("p", { className: "slot-probe" }, "Advice from the host"));
    expect(withSlot).toContain('<div class="final-remove-second-opinion"><p class="slot-probe">Advice from the host</p></div>');
    expect(withSlot.indexOf("final-remove-second-opinion")).toBeLessThan(withSlot.indexOf("final-remove-acknowledge"));
    for (const empty of [undefined, null, false, true, ""]) {
      const html = await renderWith(empty);
      expect(html).not.toContain("final-remove-second-opinion");
    }
  });

  it("never changes the acknowledgement, the delete button or the counts", async () => {
    const without = await renderWith(undefined);
    const withSlot = await renderWith(createElement("p", { className: "slot-probe" }, "Keep it and look closer"));
    // Take the slot out and the dialog is byte-for-byte the same one.
    expect(withSlot.replace(slotBlock, "")).toBe(without);
    expect(without).toContain("I understand 3 items will be deleted from");
    expect(without).toContain('class="danger-button" disabled=""');
  });

  it("hides the slot when there is nothing to delete", async () => {
    const html = await renderWith(createElement("p", null, "Advice"), (preview) => ({
      ...preview,
      eligibleTopologyGroupIds: [],
      blockedObjects: preview.objects.length,
      objects: preview.objects.map((object) => ({
        ...object,
        eligibility: "blocked" as const,
        reasonCode: "capacityBlocked" as const,
        reason: "The current verified transport is full.",
        remediation: "Split the selection into a smaller verified preview."
      }))
    }));
    expect(html).toContain(">Nothing to delete</button>");
    expect(html).not.toContain("final-remove-second-opinion");
  });
});
