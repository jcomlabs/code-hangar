// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement, Fragment } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { FinalRemoveBatchPreview, MutationActivityLog, MutationActivityOperation, MutationStoredEntry, PersistedAppRemoval, ProjectSummary } from "../types";
import { handledFinalRemoveEntryIds } from "../finalRemoveHandled";
import {
  finalRemoveProjectActionEnabled,
  finalRemoveResultMessage,
  finalRemoveVolumeQualityLabel,
  formatRecoveryTimestamp,
  groupRecoveryEntries,
  isReviewDeleteOperationKind,
  openFromRecovery,
  orderRecoveryStoredEntries,
  readRecycleChipState,
  RECOVERY_REFRESH_CONFIRM_MS,
  RecoveryView,
  recoveryEmptyState,
  recoveryHasRecords,
  recoveryFilesCardLine,
  recoveryHeldFilesCount,
  recoveryOperationBytes,
  recoveryOperationMeta,
  recoveryOperationTitle,
  recoveryPreviewItems,
  recoveryRestorableSummaryDetail,
  recoveryStatusLabel,
  recoveryStoredEntryStatusLabel,
  recycleChipsView,
  recycleSendsToCheck,
  recycleStatusChipLabels,
  restoreAllScopeForGroup,
  reviewDeleteOperationTitle,
  shouldShowFinalCleanup,
  storedEntryDisclosureLabel,
  storedEntryLocationLabel,
  storedGroupStatusLabel,
  summarizeFinalRemovePreview,
  summarizeRecovery,
  technicalActivityDisclosureLabel,
  technicalActivityPathLabel
} from "../views/RecoveryView";
import { formatBytes } from "../ui";
import { RecoveryActivityControls } from "../views/RecoveryActivityPages";

const finalRemovePreview: FinalRemoveBatchPreview = {
  previewId: "preview-1",
  previewDigest: `v2:${"a".repeat(64)}`,
  expiresAt: "2099-08-23T12:00:00Z",
  projects: [{
    groupId: "project-1", projectName: "Dead project", originalRoot: "C:\\dead-project",
    totalObjects: 3, ready: 1, needsArchiveV2: 1, blocked: 1,
    blockedSubtrees: [{ root: "linked-cache", count: 1, reasonCodes: ["unsupportedReparse"] }]
  }],
  objects: [
    {
      entryId: 1, groupId: "project-1", topologyGroupId: "topology-1", relativePath: "ready.txt",
      kind: "file", lifecycle: "held", eligibility: "ready", reasonCode: "archiveVerified", reason: "Verified",
      objectArchiveState: "objectCompleteVerified", heldVolumeId: "volume-c", heldVolumeLabel: "Windows (C:)",
      logicalBytes: 100, allocatedBytes: 4096, measurement: "exactStreams"
    },
    {
      entryId: 2, groupId: "project-1", topologyGroupId: "topology-2", relativePath: "legacy.txt",
      kind: "file", lifecycle: "held", eligibility: "needsArchiveV2", reasonCode: "legacyContentOnly", reason: "Legacy content only",
      objectArchiveState: "contentOnlyLegacy", heldVolumeId: "volume-c", heldVolumeLabel: "Windows (C:)",
      logicalBytes: 100, allocatedBytes: 4096, measurement: "exactStreams"
    },
    {
      entryId: 3, groupId: "project-1", topologyGroupId: "topology-3", relativePath: "linked-cache",
      kind: "directory", lifecycle: "held", eligibility: "blocked", reasonCode: "unsupportedReparse", reason: "Blocked",
      objectArchiveState: "none", heldVolumeId: "volume-c", heldVolumeLabel: "Windows (C:)",
      logicalBytes: 0, allocatedBytes: null, measurement: "unknown"
    }
  ],
  volumes: [{
    volumeId: "volume-c", label: "Windows (C:)", alreadyFreedFromSourceBytes: 4096,
    heldAllocatedBytes: 8192, projectedReleaseBytes: 8192, archiveRetainedAllocatedBytes: 2048,
    quality: "exactObjectAllocation"
  }],
  eligibleTopologyGroupIds: ["topology-1", "topology-2"],
  requiresElevation: true,
  maxDeleteObjects: 2,
  blockedObjects: 1,
  archivesRetained: true
};

const activityLog: MutationActivityLog = {
  enabled: true,
  message: "History loaded.",
  operations: [
    {
      id: 7,
      kind: "restore",
      status: "completed",
      recoveredBytes: null,
      createdAt: "2026-07-01T21:34:24.676492300+00:00"
    },
    {
      id: 6,
      kind: "restore",
      status: "failed",
      recoveredBytes: 512,
      createdAt: "2026-07-01T21:33:24+00:00"
    }
  ],
  items: [],
  backups: [
    { id: 2, level: "standard", destination: "C:\\backup", manifestPath: "C:\\backup\\manifest.json", verified: true, createdAt: "2026-07-01T21:30:00+00:00" },
    { id: 1, level: "standard", destination: "D:\\backup", manifestPath: "D:\\backup\\manifest.json", verified: false, createdAt: "2026-07-01T21:20:00+00:00" }
  ],
  storedEntries: [
    { id: 2, originalPath: "C:\\project\\restored.txt", storedPath: "C:\\held\\restored.txt", spaceRecovered: 0, status: "restored" },
    { id: 1, originalPath: "C:\\project\\held.txt", storedPath: "C:\\held\\held.txt", spaceRecovered: 128, status: "quarantined" }
  ]
};

describe("stored-file history pagination", () => {
  function renderPage(page: number, next: number | null, loading = false, entries = activityLog.storedEntries, totals: Partial<MutationActivityLog> = {}) {
    return renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null,
      mutationActivity: { ...activityLog, storedEntries: entries, storedEntriesNextBeforeId: next, ...totals },
      mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: null, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined,
      historyPage: page, historyLoading: loading, onHistoryPageChange: () => undefined
    }));
  }

  it("labels partial counts and provides the older-page control without expanding records", () => {
    const html = renderPage(1, 164);
    expect(html).toContain("Page 1 · 2 files");
    expect(html).toContain("Files on this page");
    // The page-only count is said once, in the banner at the top.
    expect(html).toContain("On this page, 1 file can be restored.");
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*>Newer files<\/button>/);
    expect(html).toMatch(/<button(?![^>]*disabled)[^>]*>Older files<\/button>/);
  });

  it("counts every page from the backend's totals, not this page", () => {
    // The shape the backend sends (`MutationActivityLog`, camelCase): 102 files
    // still in Recovery and 130 recorded across every page; this page shows 2.
    const html = renderPage(1, 164, false, activityLog.storedEntries, { restorableEntriesTotal: 102, storedEntriesTotal: 130 });
    expect(html).toContain("102 files can be restored. Code Hangar never overwrites a file that&#x27;s already there.");
    expect(html).not.toContain("On this page");
    expect(html).not.toContain("(this page)");
    expect(html).toContain("Can be restored</");
    expect(html).toContain("<strong>102</strong>");
    expect(html).toContain("Files listed");
    expect(html).toContain("<strong>130</strong>");
    expect(html).toContain("28 already restored or deleted");
    expect(html).not.toContain("on this page can be restored");
  });

  it("offers both complete inventories and counts their off-page records without expanding either list", () => {
    const ids = Array.from({ length: 80 }, (_, i) => 83 - i);
    const html = renderPage(1, null, false, [], {
      backups: ids.map((id) => ({ ...activityLog.backups[0], id, destination: `D:/Backup-${id}` })),
      operations: ids.map((id) => ({ ...activityLog.operations[0], id, status: "completed" })),
      backupsTotal: 83, verifiedBackupsTotal: 82, operationsTotal: 83, failedOperationsTotal: 1,
      backupsNextBeforeId: 4, operationsNextBeforeId: 4
    });
    expect(html).toContain("Browse 83 backups");
    expect(html).toContain("Browse 83 actions");
    expect(html).toContain("82 of 83 backups have every copy checked");
    expect(html).toContain("1 failed");
    expect(html).toContain("Backup-81");
    expect(html).not.toContain("Backup-80");
    expect(html).not.toContain("Pages of backups");
    expect(html).not.toContain("Pages of actions");
  });

  it("retains a way back on the last or an empty older page", () => {
    for (const entries of [activityLog.storedEntries, []]) {
      const html = renderPage(4, null, false, entries);
      expect(html).toContain(`Page 4 · ${entries.length} files`);
      expect(html).toMatch(/<button(?![^>]*disabled)[^>]*>Newer files<\/button>/);
      expect(html).toMatch(/<button[^>]*disabled=""[^>]*>Older files<\/button>/);
    }
  });

  it("disables both directions while loading and omits pagination for one complete page", () => {
    const html = renderPage(2, 84, true);
    expect(html).toContain('<span role="status">Loading…</span>');
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*>Newer files<\/button>/);
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*>Older files<\/button>/);
    expect(html).toContain("Pages of files in Recovery");
    expect(renderPage(1, null)).not.toContain("Pages of files in Recovery");
  });
});

describe("backup and action history controls", () => {
  const pages = {
    expanded: true, toggle: vi.fn(), log: activityLog, headingRef: { current: null },
    navRef: { current: null }, page: 2, next: null, loading: false, error: null,
    newer: vi.fn(), older: vi.fn(), retry: vi.fn()
  };
  for (const label of ["backups", "actions"] as const) {
    it(`keeps a way back from an empty last page of ${label} and exposes a failed read for retry`, () => {
      const props = { pages, label, total: 83, count: 0, previewLimit: 3, busy: false, enabled: true };
      const last = renderToStaticMarkup(createElement(RecoveryActivityControls, props));
      expect(last).toContain(`Page 2 · 0 ${label}`);
      expect(last).toMatch(new RegExp(`<button(?![^>]*disabled)[^>]*>Newer ${label}</button>`));
      expect(last).toMatch(new RegExp(`<button[^>]*disabled=""[^>]*>Older ${label}</button>`));
      const error = { recent: activityLog, cursors: [4], cause: "Synthetic inventory unavailable" };
      const failed = renderToStaticMarkup(createElement(RecoveryActivityControls, { ...props, pages: { ...pages, error } }));
      expect(failed).toContain('role="alert"');
      expect(failed).toContain(`Retry loading ${label}`);
      expect(failed).toContain(`Page 2 · 0 ${label}`);
      const readOnly = renderToStaticMarkup(createElement(RecoveryActivityControls, { ...props, enabled: false }));
      expect(readOnly).not.toContain(`Older ${label}`);
      expect(readOnly).not.toContain(`Retry loading ${label}`);
    });
  }
});

describe("recovery empty state", () => {
  it("keeps the successful refresh acknowledgement transient", () => {
    expect(RECOVERY_REFRESH_CONFIRM_MS).toBe(2_000);
  });

  it("explains the read-only build without implying a missing recovery record", () => {
    expect(recoveryEmptyState(false)).toMatchObject({
      title: "Recovery isn't part of this version"
    });
    expect(recoveryEmptyState(false).detail).toContain("doesn't include file actions");
    expect(recoveryEmptyState(false).detail).toContain("never moves files to a recovery folder");
    expect(recoveryEmptyState(false, "checking").title).toBe("Checking what this version can do");
    expect(recoveryEmptyState(false, "unavailable").title).toBe("Couldn't check what this version can do");
    for (const check of ["checking", "unavailable"] as const) {
      // While the capability is unknown, never claim what this version lacks.
      expect(recoveryEmptyState(false, check).detail).not.toContain("installation is read-only");
      expect(recoveryEmptyState(false, check).detail).not.toContain("doesn't include file actions");
      expect(recoveryEmptyState(false, check).detail).toContain("doesn't check again what this version can do");
    }
  });

  it("points editions with file actions to Review & clean until recovery history exists", () => {
    expect(recoveryEmptyState(true)).toMatchObject({
      title: "Nothing here yet"
    });
    expect(recoveryEmptyState(true).detail).toContain("When you back up or move files with Review & clean");
  });
});

describe("recovery timestamps", () => {
  it("removes raw ISO nanoseconds from valid journal dates", () => {
    const formatted = formatRecoveryTimestamp("2026-07-01T21:34:24.676492300+00:00");
    expect(formatted).not.toContain("T21:34:24.676492300");
    expect(formatted).toContain("2026");
  });

  it("keeps an unknown backend timestamp visible instead of hiding it", () => {
    expect(formatRecoveryTimestamp("pending clock sync")).toBe("pending clock sync");
    expect(formatRecoveryTimestamp(null)).toBe("Earlier");
  });
});

describe("project and batch final cleanup", () => {
  it("uses per-project eligibility instead of a persistent global arm", () => {
    const project = finalRemovePreview.projects[0];
    expect(finalRemoveProjectActionEnabled(project, true, false)).toBe(true);
    expect(finalRemoveProjectActionEnabled({ ...project, ready: 0, needsArchiveV2: 0, blocked: 3 }, true, false)).toBe(true);
    expect(finalRemoveProjectActionEnabled({ ...project, ready: 0, needsArchiveV2: 0, blocked: 0, totalObjects: 0 }, true, false)).toBe(false);
  });

  it("refuses project cleanup while busy, expired or in a read-only edition", () => {
    expect(finalRemoveProjectActionEnabled(finalRemovePreview.projects[0], false, false)).toBe(false);
    expect(finalRemoveProjectActionEnabled(finalRemovePreview.projects[0], true, true)).toBe(false);
    expect(finalRemoveProjectActionEnabled(finalRemovePreview.projects[0], true, false, true)).toBe(false);
  });

  it("keeps cleanup central for held records and for a server preview", () => {
    expect(shouldShowFinalCleanup(1, null, false, "backend unavailable")).toBe(true);
    expect(shouldShowFinalCleanup(0, finalRemovePreview, false, null)).toBe(true);
    expect(shouldShowFinalCleanup(0, null, true, null)).toBe(true);
    expect(shouldShowFinalCleanup(0, null, false, "read-only")).toBe(false);
    expect(shouldShowFinalCleanup(0, null, false, "dashboard command missing", false, true)).toBe(true);
  });

  it("separates ready, archive-finalization and blocked object counts", () => {
    expect(summarizeFinalRemovePreview(finalRemovePreview)).toEqual({ ready: 1, needsArchiveV2: 1, blocked: 1, blockedSubtrees: 1 });
    expect(finalRemoveVolumeQualityLabel("exactObjectAllocation")).toContain("Measured space used on disk");
    expect(finalRemoveVolumeQualityLabel("estimated")).toContain("An estimate, not a promise");
  });

  it("reports a partial batch without hiding retained archives", () => {
    expect(finalRemoveResultMessage({
      batchId: "batch-1", status: "partial", requestedObjects: 3, deletedObjects: 1,
      keptObjects: 1, failedObjects: 1, projects: [], volumes: [], items: [], archiveRetained: true
    })).toBe("1 item was deleted; 2 are still in the recovery folder or need a look. All safety archives were kept.");
  });

  it("says nothing was deleted when every selected item was kept", () => {
    expect(finalRemoveResultMessage({
      batchId: "batch-d4", status: "failed", requestedObjects: 3, deletedObjects: 0,
      keptObjects: 3, failedObjects: 0, projects: [], volumes: [], items: [], archiveRetained: true
    })).toBe("Nothing was deleted; 3 items are still in the recovery folder. All safety archives were kept.");
  });

  it("renders what can be restored before a closed permanent-delete section, without a global enable toggle", () => {
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null, mutationActivity: activityLog, mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined
    }));
    expect(html).toContain("Delete permanently from the recovery folder");
    expect(html).toContain("Delete permanently from all projects…");
    expect(html).toContain("Measured space used on disk");
    expect(html).not.toContain("Final removal (irreversible)");
    expect(html).not.toContain("Enable final removal");
    expect(html).not.toContain("Turn on permanent delete");
    expect(html).toContain("Restoring to the original folder adds the project back to your list");
    expect(html).not.toContain("does not re-register a removed project");
    expect(html).not.toContain("doesn&#x27;t add the project back");
    // Owner decision (R1): restoring comes first; permanent delete is last and closed by default.
    const restoreIndex = html.indexOf("Files in the recovery folder");
    const backupsIndex = html.search(/<h3\b[^>]*>Backups<\/h3>/);
    const deleteIndex = html.indexOf("Delete permanently from the recovery folder");
    expect(restoreIndex).toBeGreaterThanOrEqual(0);
    expect(backupsIndex).toBeGreaterThan(restoreIndex);
    expect(deleteIndex).toBeGreaterThan(backupsIndex);
    expect(html).toMatch(/<details class="activity-card final-cleanup-card"><summary/);
  });

  it("surfaces a backend-provided capacity block while keeping the review available", () => {
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null, mutationActivity: activityLog, mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: { ...finalRemovePreview, maxDeleteObjects: 1 }, finalRemovePreviewLoading: false,
      finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined
    }));
    expect(html).toContain("Too many items for one permanent delete");
    expect(html).toContain("The limit is 1 item at a time.");
    expect(html).toContain("Delete permanently from all projects…");
  });

  it("keeps the review entry point visible when every held object is capacity-blocked", () => {
    const blockedPreview: FinalRemoveBatchPreview = {
      ...finalRemovePreview,
      projects: finalRemovePreview.projects.map((project) => ({
        ...project,
        ready: 0,
        needsArchiveV2: 0,
        blocked: project.totalObjects
      })),
      objects: finalRemovePreview.objects.map((object) => ({
        ...object,
        eligibility: "blocked",
        reasonCode: "capacityBlocked"
      })),
      eligibleTopologyGroupIds: [],
      blockedObjects: finalRemovePreview.objects.length
    };
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null, mutationActivity: activityLog, mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: blockedPreview, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined
    }));
    expect(html).toContain("Delete permanently from all projects…");
    expect(html).toContain("See why they must stay…");
    // A button that only explains why items stay never tells a screen reader it deletes.
    const whyLabel = /<button[^>]*aria-label="([^"]*)"[^>]*>See why they must stay…<\/button>/.exec(html)?.[1];
    expect(whyLabel).toBe("See why they must stay… Dead project: 0 can be deleted, 3 must stay");
    expect(whyLabel).not.toContain("Delete permanently");
    expect(html).toMatch(/<button[^>]*aria-label="Delete permanently from all projects… \(1 listed[^"]*\)"[^>]*>Delete permanently from all projects…<\/button>/);
    expect(html).toContain("3 items are over the limit");
    expect(html).toContain("Would be freed: 0 B (nothing on this drive can be deleted yet)");
    expect(formatBytes(8192)).toBe("8.0 KB");
    expect(html).not.toContain(`Would be freed: about ${formatBytes(8192)}`);
    expect(html).not.toContain(formatBytes(8192) + " (nothing");
  });

  it("shows a specific unavailable reason and refuses a legacy single-entry fallback", () => {
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null, mutationActivity: activityLog, mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: null, finalRemovePreviewLoading: false,
      finalRemoveUnavailableReason: "Object archive v2 command is missing.", finalRemoveResult: null,
      advancedMode: false, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined
    }));
    expect(html).toContain("Delete permanently isn&#x27;t available right now");
    expect(html).toContain("Not available right now. Open to see why.");
    expect(html).toContain("Object archive v2 command is missing.");
    expect(html).toContain("won&#x27;t try an older, less safe way to delete instead");
    expect(html).not.toContain(">Final remove<");
  });

  it("keeps a persisted interrupted batch visible and stoppable even with empty history", () => {
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true,
      mutationMessage: null,
      mutationActivity: { enabled: true, message: "Current", operations: [], items: [], backups: [], storedEntries: [] },
      mutationBusy: true,
      finalRemoveExecutionUnknown: true,
      finalRemoveProgress: { batchId: "batch-persisted", phase: "roundtrip", total: 4, completed: 2 },
      finalRemoveJobId: "job-persisted",
      finalRemoveBatchId: "batch-persisted",
      finalRemovePreview: null,
      finalRemovePreviewLoading: false,
      finalRemoveUnavailableReason: "Persisted final-cleanup work requires reconciliation.",
      finalRemoveResult: null,
      advancedMode: false, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined
    }));
    expect(html).toContain("Checking how the last permanent delete ended");
    expect(html).toContain("batch-persisted");
    expect(html).toContain("Cancel the safety archive step");
    expect(html).not.toContain("Nothing here yet");
    // An unfinished delete must never hide behind the closed section.
    expect(html).toMatch(/<details class="activity-card final-cleanup-card" open="">/);
  });

  it("keeps in-session unknown work visible by immutable identity even without an unavailable-reason string", () => {
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true,
      mutationMessage: null,
      mutationActivity: { enabled: true, message: "Current", operations: [], items: [], backups: [], storedEntries: [] },
      mutationBusy: true,
      finalRemoveExecutionUnknown: true,
      finalRemoveProgress: { batchId: "batch-timeout", phase: "deleting", total: 8, completed: 3 },
      finalRemoveJobId: "job-timeout",
      finalRemoveBatchId: "batch-timeout",
      finalRemovePreview: null,
      finalRemovePreviewLoading: true,
      finalRemoveUnavailableReason: null,
      finalRemoveResult: null,
      advancedMode: false, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined
    }));
    expect(html).toContain("Checking how the last permanent delete ended");
    expect(html).toContain("batch-timeout");
    expect(html).toContain("job-timeout");
    expect(html).toContain("Stop after the current group of files");
    expect(html).toContain("can&#x27;t confirm how the last permanent delete ended yet");
    expect(html).toContain("Don&#x27;t start it again");
  });

  it("shows an acknowledged stop as pending at the topology-group boundary", () => {
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true,
      mutationMessage: null,
      mutationActivity: { enabled: true, message: "Current", operations: [], items: [], backups: [], storedEntries: [] },
      mutationBusy: true,
      finalRemoveExecutionUnknown: true,
      finalRemoveProgress: { batchId: "batch-stopping", phase: "stoppingAfterCurrentTopologyGroup", total: 8, completed: 3 },
      finalRemoveJobId: "job-stopping",
      finalRemoveBatchId: "batch-stopping",
      finalRemovePreview: null,
      finalRemovePreviewLoading: true,
      finalRemoveUnavailableReason: "The batch is still reaching a terminal boundary.",
      finalRemoveResult: null,
      advancedMode: false, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined
    }));
    expect(html).toContain("Stop requested…");
    expect(html).toContain("Last step: Stopping after the current group of files");
    expect(html).not.toContain(">Stop after the current group of files<");
    expect(html).toContain("disabled");
  });
});

describe("recovery overview and progressive disclosure", () => {
  it("labels a content-mismatched restore as manual-review history, not held data", () => {
    expect(recoveryStoredEntryStatusLabel("restore_content_mismatch")).toBe(
      "The restored file doesn't match the saved copy; check it yourself"
    );
    expect(recoveryStoredEntryStatusLabel("permanently_deleted")).toBe(
      "Deleted permanently; safety archive kept"
    );
    expect(recoveryStoredEntryStatusLabel("quarantined")).toBe("In the recovery folder");
  });

  it("summarizes what is actionable separately from local history", () => {
    const summary = summarizeRecovery(activityLog, 2);
    expect(summary).toEqual({
      heldFiles: 1,
      heldFilesTotal: null,
      appListings: 2,
      restorableNow: 3,
      storedRecords: 2,
      storedRecordsTotal: null,
      resolvedStoredRecords: 1,
      verifiedBackups: 1,
      totalBackups: 2,
      diskActions: 2,
      failedActions: 1
    });
    expect(recoveryRestorableSummaryDetail(summary)).toBe("1 file + 2 AI app project lists");
    expect(recoveryHasRecords(activityLog, 0)).toBe(true);
  });

  it("takes what can be restored from every page's total in the same refresh", () => {
    const summary = summarizeRecovery({ ...activityLog, restorableEntriesTotal: 102, storedEntriesTotal: 130 }, 2);
    expect(summary.heldFiles).toBe(1);
    expect(summary.heldFilesTotal).toBe(102);
    expect(summary.storedRecordsTotal).toBe(130);
    expect(summary.restorableNow).toBe(104);
    expect(recoveryRestorableSummaryDetail(summary)).toBe("102 files + 2 AI app project lists");
    expect(recoveryHeldFilesCount(summary)).toBe(102);
    expect(recoveryFilesCardLine(summary)).toBe("102 files can be restored.");
    expect(recoveryFilesCardLine({ ...summary, heldFiles: 0 })).toBe("102 files can be restored, all on other pages.");
    expect(recoveryFilesCardLine({ ...summary, heldFilesTotal: 0 })).toBe("Nothing to restore. 1 file here was already restored or deleted.");
    // A total below what this page shows is stale: the page count stands.
    const stale = summarizeRecovery({ ...activityLog, restorableEntriesTotal: 0, storedEntriesTotal: 1 }, 0);
    expect(stale.heldFilesTotal).toBeNull();
    expect(stale.storedRecordsTotal).toBeNull();
    expect(stale.restorableNow).toBe(1);
    expect(recoveryFilesCardLine(stale)).toBe("1 file on this page can be restored.");
  });

  it("leads a group's status line with the same count as its Restore all button", () => {
    expect(storedGroupStatusLabel(80, 80, 1139)).toBe("1139 can be restored · 80 on this page");
    // No count from other pages, or one no larger than the page: the page's count stands.
    expect(storedGroupStatusLabel(80, 80)).toBe("80 can be restored");
    expect(storedGroupStatusLabel(80, 80, 80)).toBe("80 can be restored");
    expect(storedGroupStatusLabel(82, 80, null)).toBe("80 can be restored · 2 already restored or deleted");
    expect(storedGroupStatusLabel(3, 0, 10)).toBe("3 files already restored or deleted · nothing to restore");
  });

  it("shows what a move moved, not the space it freed, and keeps freed space for deletes", () => {
    // The shape the backend sends (`MutationActivityOperation`, camelCase): a
    // same-drive move frees nothing (recoveredBytes 0) but moved 114 MB.
    const move: MutationActivityOperation = {
      id: 40, kind: "quarantine", status: "done", targetNodeId: null, targetFingerprint: null,
      recoveredBytes: 0, doneItemBytes: 119_537_664,
      createdAt: "2026-10-20T09:00:00Z", startedAt: "2026-10-20T09:00:01Z", finishedAt: "2026-10-20T09:00:05Z", error: null
    };
    expect(recoveryOperationBytes(move)).toBe(119_537_664);
    expect(recoveryOperationMeta(move)).toMatch(/^114\.0 MB · /);
    expect(recoveryOperationMeta(move)).not.toContain("0 B");
    // An older record without the moved size shows no byte figure rather than "0 B".
    expect(recoveryOperationBytes({ ...move, doneItemBytes: null })).toBeNull();
    expect(recoveryOperationMeta({ ...move, doneItemBytes: undefined })).not.toContain(" B");
    // A delete keeps the space it freed, even when it moved a different amount.
    const purge: MutationActivityOperation = { ...move, id: 41, kind: "purge", recoveredBytes: 2048, doneItemBytes: 4096 };
    expect(recoveryOperationBytes(purge)).toBe(2048);
    expect(recoveryOperationMeta(purge)).toMatch(/^2\.0 KB · /);
  });

  it("keeps long collections collapsed until requested", () => {
    expect(recoveryPreviewItems([1, 2, 3, 4, 5], false)).toEqual([1, 2, 3]);
    expect(recoveryPreviewItems([1, 2, 3, 4, 5], true)).toEqual([1, 2, 3, 4, 5]);
    expect(storedEntryDisclosureLabel(6, 0, false)).toBe("Show 6 files already restored or deleted");
    expect(storedEntryDisclosureLabel(6, 2, false)).toBe("Show 4 files already restored or deleted");
    expect(storedEntryDisclosureLabel(6, 2, true)).toBe("Hide restored and deleted files");
    expect(technicalActivityDisclosureLabel(42)).toBe("Show technical details (30 of 42)");
  });

  it("orders held files before completed history", () => {
    const entries: MutationStoredEntry[] = [
      { id: 9, originalPath: "restored", storedPath: "stored", spaceRecovered: 0, status: "restored" },
      { id: 3, originalPath: "held", storedPath: "stored", spaceRecovered: 20, status: "quarantined" }
    ];
    expect(orderRecoveryStoredEntries(entries).map((entry) => entry.id)).toEqual([3, 9]);
  });

  it("omits empty byte placeholders and cleans technical path prefixes", () => {
    const meta = recoveryOperationMeta(activityLog.operations[0]);
    expect(meta).toContain("2026");
    expect(meta).not.toContain("—");
    expect(technicalActivityPathLabel({
      id: 1,
      operationId: 7,
      action: "move",
      status: "done",
      fromPath: "\\\\?\\C:\\held\\file.txt",
      toPath: "\\\\?\\C:\\project\\file.txt"
    })).toBe("C:\\held\\file.txt -> C:\\project\\file.txt");
  });
});

describe("restoring files by project", () => {
  const project = { id: 5, name: "Payments API", path: "C:\\work\\payments", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" } as ProjectSummary;
  const entries: MutationStoredEntry[] = [
    { id: 11, originalPath: "C:\\work\\payments\\a.txt", storedPath: "D:\\held\\a.txt", spaceRecovered: 0, status: "quarantined" },
    { id: 12, originalPath: "C:\\work\\payments\\b.txt", storedPath: "D:\\held\\b.txt", spaceRecovered: 0, status: "quarantined" },
    { id: 13, originalPath: "C:\\work\\payments\\c.txt", storedPath: "D:\\held\\c.txt", spaceRecovered: 0, status: "permanently_deleted" },
    { id: 14, operationId: 9, originalPath: "E:\\gone\\x.txt", storedPath: "D:\\held\\x.txt", spaceRecovered: 0, status: "quarantined" }
  ];
  function render(extra: Partial<Parameters<typeof RecoveryView>[0]> = {}) {
    return renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null,
      mutationActivity: { ...activityLog, storedEntries: entries },
      mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: null, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [project], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, runMutationRestoreAll: () => undefined,
      onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined,
      ...extra
    }));
  }

  it("groups files by project and names a removed project from the permanent-delete list", () => {
    const groups = groupRecoveryEntries(entries, [project], [{ groupId: "g", projectName: "Old tool", originalRoot: "E:\\gone" }]);
    expect(groups.map((group) => [group.label, group.held.map((entry) => entry.id), group.done.map((entry) => entry.id)])).toEqual([
      ["Payments API", [12, 11], [13]],
      ["Old tool", [14], []]
    ]);
    expect(groupRecoveryEntries(entries, [project])[1]?.label).toBe("A project not in your list");
    // The same entries through the function App uses for Mark as handled.
    expect(handledFinalRemoveEntryIds(entries, null)).toEqual([13]);
  });

  it("shows every file that can be restored without expanding, plus Restore all for a project with several", () => {
    const html = render();
    expect(html).toContain("Restore all 2 files");
    expect(html).toContain('aria-label="Restore all 2 files from Payments API"');
    expect(html.match(/>Restore<\/button>/g)).toHaveLength(3);
    expect(html.match(/>Restore to another folder…<\/button>/g)).toHaveLength(3);
    // Label in name: the accessible name starts with the words on the button.
    expect(html.match(/<button[^>]*aria-label="Restore to another folder… [^"]+"[^>]*>Restore to another folder…<\/button>/g)).toHaveLength(3);
    // Only one file of "A project not in your list": no group button for a single file.
    expect(html.match(/>Restore all \d+ files<\/button>/g)).toHaveLength(1);
    // Files already deleted stay behind the history switch until asked for.
    expect(html).not.toContain("C:\\work\\payments\\c.txt");
    expect(html).toContain("Show 1 file already restored or deleted");
  });

  it("disables Restore all while another file action runs and shows its progress with a stop", () => {
    const html = render({
      mutationBusy: true,
      restoreAllProgress: { label: "Payments API", done: 1, total: 2, stopping: false },
      onStopRestoreAll: () => undefined
    });
    expect(html).toContain("Restoring files from Payments API…");
    expect(html).toContain("1 of 2 files done");
    expect(html).toMatch(/<button[^>]*>Stop after this file<\/button>/);
    // Off, but focusable and described by its reason (design round, 27 Nov 2026).
    expect(html).toMatch(/<button type="button" class="secondary-button" aria-disabled="true" aria-describedby="[^"]+" aria-label="Restore all 2 files/);
  });

  it("lists each file that did not go back, and never reports a skipped file as restored", () => {
    const html = render({
      restoreAllResult: {
        label: "Payments API",
        total: 3,
        summary: "Restored 1 of 3 files from Payments API.",
        items: [
          { entryId: 11, path: "C:\\work\\payments\\a.txt", outcome: "restored" },
          { entryId: 12, path: "C:\\work\\payments\\b.txt", outcome: "conflict" },
          { entryId: 15, path: "C:\\work\\payments\\d.txt", outcome: "notTried" }
        ]
      }
    });
    expect(html).toContain("Last group restore for Payments API");
    expect(html).toContain("Restored 1 of 3 files from Payments API.");
    expect(html).toContain("Not restored: a file was already in its place (nothing was overwritten)");
    expect(html).toContain("Not attempted during this restore");
    expect(html).toContain("Show the 1 file restored");
    expect(html).toContain("In the recovery folder · Not restored: a file was already in its place");
  });

  it("keeps the group attempt as history when a later individual restore changes the refreshed inventory", () => {
    const stored = entries.slice(0, 3);
    const result = {
      label: "Payments API", total: 3, summary: "Restored 1 of 3 files from Payments API.",
      items: [
        { entryId: 11, path: stored[0].originalPath, outcome: "restored" },
        { entryId: 12, path: stored[1].originalPath, outcome: "conflict" },
        { entryId: 13, path: stored[2].originalPath, outcome: "unknown", detail: "Restore response unavailable." }
      ]
    } satisfies NonNullable<Parameters<typeof RecoveryView>[0]["restoreAllResult"]>;
    const showInventory = (resolved: number[]) => render({
      restoreAllResult: result,
      mutationActivity: { ...activityLog, storedEntries: stored.map((entry) => ({
        ...entry, status: resolved.includes(entry.id) ? "restored" : "quarantined"
      })) }
    });
    const before = showInventory([11]);
    expect(before).toContain("2 can be restored · 1 already restored or deleted");
    const after = showInventory([11, 12, 13]);
    expect(after).toContain("3 files already restored or deleted · nothing to restore");
    expect(after).not.toContain("In the recovery folder · Not restored");
    for (const page of [before, after]) {
      expect(page).toContain("Last group restore for Payments API");
      expect(page).toContain("Restored 1 of 3 files from Payments API.");
      expect(page).toContain("Not restored: a file was already in its place");
      expect(page).toContain("Result unconfirmed. Refresh to check the file.");
      expect(page).toContain("Restore response unavailable.");
    }
  });

  it("highlights the file a request asked about and opens the permanent-delete section", () => {
    const html = render({ focusPath: "C:\\work\\payments\\a.txt", onClearFocus: () => undefined });
    expect(html).toContain("You came here from a request to delete a file permanently");
    expect(html).toContain("Nothing is approved or deleted unless you confirm it here yourself");
    expect(html).toContain("recovery-entry-group has-held is-focused");
    expect(html).toMatch(/<details class="activity-card final-cleanup-card" open="">/);
    expect(render()).not.toContain("You came here from a request");
  });

  it("gives every Recovery control hover help that says what it does", () => {
    const html = render({
      finalRemovePreview,
      appRemovals: [{ id: "r1", projectName: "Payments API", removedAtUnix: 1, records: [{ app: "Cursor" }] }] as unknown as PersistedAppRemoval[],
      restoreAllResult: { label: "Payments API", total: 2, summary: "Restored 1 of 2 files from Payments API.", items: [
        { entryId: 11, path: "C:\\work\\payments\\a.txt", outcome: "restored" },
        { entryId: 12, path: "C:\\work\\payments\\b.txt", outcome: "conflict" }
      ] },
      onDismissRestoreAll: () => undefined,
      focusPath: "C:\\work\\payments\\a.txt",
      onClearFocus: () => undefined,
      onHistoryPageChange: () => undefined,
      historyPage: 2
    });
    // ConceptHelp's own "?" button belongs to the shared help component.
    const controls = [...html.matchAll(/<(button|summary)\b[^>]*>/g)].map((match) => match[0]).filter((tag) => !tag.includes("help-popover"));
    expect(controls.length).toBeGreaterThan(10);
    for (const tag of controls) expect(tag).toMatch(/data-help="[^"]{20,}"/);
  });

  it("says at the top why restoring is paused while the last permanent delete's outcome is unknown", () => {
    const appRemovals = [{ id: "r1", projectName: "Payments API", removedAtUnix: 1, records: [{ app: "Cursor" }] }] as unknown as PersistedAppRemoval[];
    const html = render({ mutationBusy: true, finalRemoveExecutionUnknown: true, finalRemoveJobId: "job-1", finalRemoveBatchId: "batch-1", appRemovals });
    const pauseIndex = html.indexOf("Restoring is paused");
    expect(pauseIndex).toBeGreaterThanOrEqual(0);
    expect(pauseIndex).toBeLessThan(html.indexOf("Files in the recovery folder"));
    expect(html).toContain("Code Hangar can&#x27;t confirm how the last permanent delete ended. Don&#x27;t start it again.");
    expect(html).toMatch(/<button[^>]*data-help="[^"]{20,}"[^>]*>Show the details<\/button>/);
    // The usual "can be restored" line would contradict the disabled buttons.
    expect(html).not.toContain("can be restored. Code Hangar never overwrites");
    const restoreButtons = [...html.matchAll(/<button[^>]*>Restore(?: to another folder…| all \d+ files)?<\/button>/g)].map((match) => match[0]);
    expect(restoreButtons).toHaveLength(8);
    for (const tag of restoreButtons) {
      expect(tag).toContain('aria-disabled="true"');
      expect(tag).toContain("Paused until Code Hangar knows how the last permanent delete ended");
    }
    // The details it points to are open at the bottom.
    expect(html).toMatch(/<details class="activity-card final-cleanup-card" open="">/);
    expect(html.indexOf("Checking how the last permanent delete ended")).toBeGreaterThan(html.indexOf("Files in the recovery folder"));
    const busy = render({ mutationBusy: true });
    expect(busy).not.toContain("Restoring is paused");
    expect(busy).toContain("Wait for the current file action to finish.");
    expect(render()).not.toContain("Restoring is paused");
    expect(render()).not.toContain("Paused until Code Hangar knows");
  });

  it("says a file is Now in the recovery folder only while it is there", () => {
    expect(storedEntryLocationLabel({ status: "quarantined", storedPath: "\\\\?\\D:\\held\\a.txt" })).toBe("Now in: D:\\held\\a.txt");
    for (const status of ["restored", "restore_content_mismatch", "purged", "final_removed", "permanently_deleted"]) {
      const label = storedEntryLocationLabel({ status, storedPath: "D:\\held\\c.txt" }, true);
      expect(label).toBe("Was in the recovery folder at D:\\held\\c.txt");
      expect(label).not.toContain("Now in");
    }
    // A state Code Hangar can't place (a delete in progress) makes no location claim.
    expect(storedEntryLocationLabel({ status: "deleting", storedPath: "D:\\held\\c.txt" })).toBeNull();
    expect(storedEntryLocationLabel({ status: "deleting", storedPath: "D:\\held\\c.txt" }, true)).toBe("Recovery folder path: D:\\held\\c.txt");
    const html = render();
    expect(html).toContain("Now in: D:\\held\\a.txt");
    // Rows behind "Show … already restored or deleted" use the same label, never a bare "Now in".
    const source = readFileSync(new URL("../views/RecoveryView.tsx", import.meta.url), "utf8");
    expect(source).toContain("storedEntryLocationLabel(entry, advancedMode)");
    expect(source).not.toMatch(/<small>Now in:/);
  });
});

describe("Restore all covers the whole project, on every page", () => {
  const payments = { id: 5, name: "Payments API", path: "C:\\work\\payments", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" } as ProjectSummary;
  const cli = { id: 6, name: "Payments CLI", path: "C:\\work\\payments\\tools\\cli", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" } as ProjectSummary;
  const billing = { id: 7, name: "Billing", path: "D:\\billing", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" } as ProjectSummary;
  const removed = [{ groupId: "g-old", projectName: "Old tool", originalRoot: "E:\\gone" }, { groupId: "g-inner", projectName: "Inner", originalRoot: "E:\\gone\\inner" }];
  const held = (id: number, originalPath: string, operationId: number | null = 9): MutationStoredEntry => ({ id, operationId, originalPath, storedPath: `H:\\held\\${id}`, spaceRecovered: 0, status: "quarantined" });
  const entries = [
    held(1, "C:\\work\\payments\\a.txt"),
    held(2, "C:\\work\\payments\\tools\\cli\\main.rs"),
    held(3, "E:\\gone\\x.txt"),
    held(4, "E:\\gone\\inner\\y.txt"),
    held(5, "F:\\loose\\z.txt", 12),
    held(6, "G:\\nowhere\\w.txt", null)
  ];
  const groups = groupRecoveryEntries(entries, [payments, cli, billing], removed);
  const group = (label: string) => {
    const found = groups.find((candidate) => candidate.label === label && (label !== "A project not in your list" || candidate.operationId !== null));
    if (!found) throw new Error(`no group ${label}`);
    return found;
  };

  it("asks the backend for the project's folder, minus the projects nested inside it", () => {
    const { scope, belongs } = restoreAllScopeForGroup(group("Payments API"), [payments, cli, billing], removed);
    expect(scope).toEqual({ kind: "folder", root: "C:\\work\\payments", excludeRoots: ["C:\\work\\payments\\tools\\cli"] });
    // The same rule as the page, also for paths written the other ways Windows allows.
    expect(belongs({ originalPath: "\\\\?\\C:\\WORK\\Payments\\docs\\b.md" })).toBe(true);
    expect(belongs({ originalPath: "C:/work/payments/c.md" })).toBe(true);
    expect(belongs({ originalPath: "C:\\work\\payments\\tools\\cli\\main.rs" })).toBe(false);
    expect(belongs({ originalPath: "C:\\work\\payments-old\\x.rs" })).toBe(false);
  });

  it("lists a removed project by its old folder, and an unknown project by the action that moved it", () => {
    const old = restoreAllScopeForGroup(group("Old tool"), [payments, cli, billing], removed);
    expect(old.scope).toEqual({ kind: "folder", root: "E:\\gone", excludeRoots: ["E:\\gone\\inner"] });
    expect(old.belongs({ originalPath: "E:\\gone\\later.txt" })).toBe(true);
    expect(old.belongs({ originalPath: "E:\\gone\\inner\\y.txt" })).toBe(false);
    const loose = restoreAllScopeForGroup(group("A project not in your list"), [payments, cli, billing], removed);
    expect(loose.scope).toEqual({
      kind: "action",
      operationId: 12,
      excludeRoots: ["C:\\work\\payments", "C:\\work\\payments\\tools\\cli", "D:\\billing", "E:\\gone", "E:\\gone\\inner"]
    });
    expect(loose.belongs({ originalPath: "F:\\elsewhere\\q.txt", operationId: 12 })).toBe(true);
    expect(loose.belongs({ originalPath: "F:\\elsewhere\\q.txt", operationId: 13 })).toBe(false);
    expect(loose.belongs({ originalPath: "D:\\billing\\q.txt", operationId: 12 })).toBe(false);
    const unrecorded = groups.find((candidate) => candidate.key === "operation:unknown");
    expect(unrecorded).toBeDefined();
    expect(restoreAllScopeForGroup(unrecorded!, [payments], []).scope).toEqual({ kind: "action", operationId: null, excludeRoots: ["C:\\work\\payments"] });
  });

  it("keeps case-sensitive project twins separate and fails closed on an ambiguous spelling", () => {
    const upper = { ...payments, id: 30, name: "Upper", path: "C:\\case\\Foo" };
    const lower = { ...payments, id: 31, name: "Lower", path: "C:\\case\\foo" };
    const twins = groupRecoveryEntries([
      held(30, "C:\\case\\Foo\\upper.txt"),
      held(31, "C:\\case\\foo\\lower.txt"),
      held(32, "C:\\case\\FOO\\ambiguous.txt", 18)
    ], [upper, lower]);
    expect(twins.find((candidate) => candidate.label === "Upper")?.held.map((entry) => entry.id)).toEqual([30]);
    expect(twins.find((candidate) => candidate.label === "Lower")?.held.map((entry) => entry.id)).toEqual([31]);
    expect(twins.find((candidate) => candidate.operationId === 18)?.held.map((entry) => entry.id)).toEqual([32]);

    const upperTarget = restoreAllScopeForGroup(twins.find((candidate) => candidate.label === "Upper")!, [upper, lower]);
    expect(upperTarget.belongs({ originalPath: "C:\\case\\Foo\\another.txt" })).toBe(true);
    expect(upperTarget.belongs({ originalPath: "C:\\case\\foo\\lower.txt" })).toBe(false);
    expect(upperTarget.belongs({ originalPath: "C:\\case\\FOO\\ambiguous.txt" })).toBe(false);
  });

  it("uses one ordinary Windows case alias only as a backend-verified candidate", () => {
    const ordinary = { ...payments, id: 40, name: "Ordinary", path: "C:\\work\\OrdinaryProject" };
    const groups = groupRecoveryEntries(
      [held(40, "c:/WORK/ordinaryproject/note.txt")],
      [ordinary]
    );
    expect(groups).toHaveLength(1);
    expect(groups[0].label).toBe("Ordinary");
    const target = restoreAllScopeForGroup(groups[0], [ordinary]);
    expect(target.belongs({ originalPath: "C:\\WORK\\ORDINARYPROJECT\\next.txt" })).toBe(true);
    expect(target.scope).toEqual({ kind: "folder", root: ordinary.path, excludeRoots: [] });
  });

  function render(next: number | null, extra: Partial<Parameters<typeof RecoveryView>[0]> = {}) {
    return renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null,
      mutationActivity: { ...activityLog, storedEntries: [held(11, "C:\\work\\payments\\a.txt"), held(12, "C:\\work\\payments\\b.txt"), held(14, "E:\\gone\\x.txt")], storedEntriesNextBeforeId: next },
      mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: null, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [payments], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, runMutationRestoreAll: () => undefined,
      onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined,
      onHistoryPageChange: () => undefined,
      ...extra
    }));
  }

  it("names the count only when this page shows every file, and offers Restore all on every group otherwise", () => {
    const single = render(null);
    expect(single).toContain(">Restore all 2 files</button>");
    expect(single).toContain('aria-label="Restore all 2 files from Payments API"');
    expect(single).not.toContain(">Restore all files</button>");
    const paged = render(40);
    // More pages: the page count isn't the project's total, so no number until Restore all counts them.
    expect(paged).not.toMatch(/>Restore all \d+ files<\/button>/);
    expect(paged.match(/>Restore all files<\/button>/g)).toHaveLength(2);
    expect(paged).toContain('aria-label="Restore all files from Payments API, including those on other pages"');
    expect(paged).toContain("on every page, one at a time. You see the total before anything starts.");
    for (const tag of paged.match(/<button[^>]*>Restore all files<\/button>/g) ?? []) expect(tag).toMatch(/data-help="[^"]{20,}"/);
    // Page 2 of Recovery: also not the whole list.
    expect(render(null, { historyPage: 2 })).toContain(">Restore all files</button>");
  });

  it("keeps a single Restore's conflict on the file's row, even with no Restore all result", () => {
    const html = render(null, { restoreRowOutcomes: new Map([[12, "conflict"]]) });
    expect(html).toContain("In the recovery folder · Not restored: a file was already in its place (nothing was overwritten)");
    expect(html.match(/Not restored: a file was already in its place/g)).toHaveLength(1);
    // The row's own latest result wins over an older Restore all card.
    const newer = render(null, {
      restoreRowOutcomes: new Map([[12, "unknown"]]),
      restoreAllResult: { label: "Payments API", total: 2, summary: "Restored 0 of 2 files from Payments API.", items: [
        { entryId: 11, path: "C:\\work\\payments\\a.txt", outcome: "notTried" },
        { entryId: 12, path: "C:\\work\\payments\\b.txt", outcome: "conflict" }
      ] }
    });
    expect(newer).toContain("In the recovery folder · Result unconfirmed. Refresh to check the file.");
    expect(newer).toContain("In the recovery folder · Not attempted during this restore");
    // A restored file has left the list, so no row claims it was restored.
    expect(render(null, { restoreRowOutcomes: new Map([[11, "restored"]]) })).not.toContain("· Restored");
  });
});

describe("Review & clean deletes in Recovery (Screen 8)", () => {
  const payments = { id: 5, name: "Payments API", path: "C:\\Projects\\Payments API", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" } as ProjectSummary;
  const afterBackup: MutationActivityOperation = {
    id: 31, kind: "delete_after_backup", status: "done", recoveredBytes: null, createdAt: "2026-09-25T10:00:00+00:00",
    reviewDelete: { mode: "backupThenDelete", targetRoot: "C:\\Projects\\Payments API", doneFiles: 1240, backup: { id: 4, folder: "D:\\Backups\\Payments API" } }
  };
  const recycled: MutationActivityOperation = {
    id: 32, kind: "recycle", status: "done", recoveredBytes: null, createdAt: "2026-09-25T10:05:00+00:00",
    reviewDelete: { mode: "recycleBin", targetRoot: "C:\\Projects\\Payments API", doneFiles: 1240, recycleItems: 12 }
  };
  const noBackup: MutationActivityOperation = {
    id: 33, kind: "delete_no_backup", status: "done", recoveredBytes: 2_254_857_830, createdAt: "2026-09-25T10:10:00+00:00",
    reviewDelete: { mode: "noBackup", targetRoot: "C:\\Projects\\Payments API", doneFiles: 1240 }
  };
  const log = (operations: MutationActivityOperation[], backups: MutationActivityLog["backups"] = []): MutationActivityLog => ({
    enabled: true, message: "Past actions loaded.", operations, items: [], backups, storedEntries: []
  });
  function render(extra: Partial<Parameters<typeof RecoveryView>[0]> = {}) {
    return renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null,
      mutationActivity: log([afterBackup, recycled, noBackup]),
      mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: null, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [payments], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined,
      ...extra
    }));
  }
  const withCallbacks = {
    loadRecycleStatus: async () => [],
    onOpenBackupFolder: () => undefined,
    onOpenRecycleBin: () => undefined
  };

  it("titles each delete mode as Screen 8 does, with the project, the count and the backup", () => {
    expect(reviewDeleteOperationTitle(afterBackup, [payments])).toBe("Delete after backup · Payments API · 1,240 files · backup in D:\\Backups\\Payments API");
    expect(reviewDeleteOperationTitle(recycled, [payments])).toBe("Sent to the Recycle Bin · Payments API · 12 items");
    expect(reviewDeleteOperationTitle(noBackup, [payments])).toBe("Delete permanently, no backup · Payments API · 1,240 files");
    // A failure reads as the attempt, never as if it happened.
    expect(recoveryOperationTitle({ kind: "delete_after_backup", status: "failed" })).toBe("Delete after backup · didn't finish");
    expect(recoveryOperationTitle({ kind: "recycle", status: "failed" })).toBe("Send to the Recycle Bin · didn't finish");
    // The backend's batch kind for Recovery's Delete permanently (native QA 25 Sep showed it raw).
    expect(recoveryOperationTitle({ kind: "permanent_delete_batch", status: "failed" })).toBe("Permanent delete · didn't finish");
    expect(recoveryOperationTitle({ kind: "permanent_delete_batch", status: "done" })).toBe("Deleted permanently");
    expect(recoveryOperationTitle({ kind: "delete_no_backup", status: "failed" })).toBe("Delete permanently, no backup · didn't finish");
  });

  it("says a number is only what this action deleted or sent when it didn't finish", () => {
    const failed = { ...afterBackup, status: "failed", reviewDelete: { ...afterBackup.reviewDelete!, doneFiles: 600 } };
    expect(reviewDeleteOperationTitle(failed, [payments])).toBe("Delete after backup · didn't finish · Payments API · 600 files deleted · backup in D:\\Backups\\Payments API");
    const stopped = { ...noBackup, status: "stopped", reviewDelete: { ...noBackup.reviewDelete!, doneFiles: 1 } };
    expect(reviewDeleteOperationTitle(stopped, [payments])).toBe("Delete permanently, no backup · Payments API · 1 file deleted");
    const interrupted = { ...recycled, status: "interrupted_settled", reviewDelete: { ...recycled.reviewDelete!, recycleItems: 5 } };
    expect(reviewDeleteOperationTitle(interrupted, [payments])).toBe("Sent to the Recycle Bin · Payments API · 5 items sent");
    // Without an item count the send is counted in files.
    expect(reviewDeleteOperationTitle({ ...recycled, reviewDelete: { ...recycled.reviewDelete!, recycleItems: null } }, [payments])).toBe("Sent to the Recycle Bin · Payments API · 1,240 files");
    for (const operation of [failed, stopped, interrupted]) {
      const title = reviewDeleteOperationTitle(operation, [payments]);
      expect(title).not.toMatch(/undo|undid|rolled back|put back|restored/i);
    }
  });

  it("names the project the same way Windows paths match elsewhere, and shows the folder otherwise", () => {
    const written = { ...noBackup, reviewDelete: { ...noBackup.reviewDelete!, targetRoot: "\\\\?\\c:/projects/payments api\\" } };
    expect(reviewDeleteOperationTitle(written, [payments])).toBe("Delete permanently, no backup · Payments API · 1,240 files");
    const subfolder = { ...noBackup, reviewDelete: { ...noBackup.reviewDelete!, targetRoot: "C:\\Projects\\Payments API\\dist" } };
    expect(reviewDeleteOperationTitle(subfolder, [payments])).toBe("Delete permanently, no backup · C:\\Projects\\Payments API\\dist · 1,240 files");
    // A deleted project may have left the list: the folder names it.
    expect(reviewDeleteOperationTitle(noBackup, [])).toBe("Delete permanently, no backup · C:\\Projects\\Payments API · 1,240 files");
    // An older row without the recorded details keeps the plain title.
    expect(reviewDeleteOperationTitle({ kind: "recycle", status: "done" }, [payments])).toBe("Sent to the Recycle Bin");
  });

  it("recognises only the three delete kinds", () => {
    for (const kind of ["delete_after_backup", "delete_no_backup", "recycle"]) expect(isReviewDeleteOperationKind(kind)).toBe(true);
    for (const kind of ["quarantine", "restore", "backup", "final_remove", "purge", "recycle_bin", ""]) expect(isReviewDeleteOperationKind(kind)).toBe(false);
  });

  it("labels the delete statuses plainly and never as undone", () => {
    expect(recoveryStatusLabel("stopped")).toBe("Stopped");
    expect(recoveryStatusLabel("executing")).toBe("In progress");
    expect(recoveryStatusLabel("interrupted_settled")).toBe("Interrupted, then checked");
    expect(recoveryStatusLabel("done")).toBe("Done");
  });

  it("shows the three rows in Past actions with Open backup folder and Open Recycle Bin", () => {
    const html = render(withCallbacks);
    expect(html).toContain("<strong>Delete after backup · Payments API · 1,240 files · backup in D:\\Backups\\Payments API</strong>");
    expect(html).toContain("<strong>Sent to the Recycle Bin · Payments API · 12 items</strong>");
    expect(html).toContain("<strong>Delete permanently, no backup · Payments API · 1,240 files</strong>");
    expect(html.match(/>Open backup folder<\/button>/g)).toHaveLength(1);
    expect(html.match(/>Open Recycle Bin<\/button>/g)).toHaveLength(1);
    // The live chips are checked after the first paint; until then the row says so.
    expect(html).toContain("Checking where these items are now…");
    expect(html).toContain("Moves, restores, deletes and Recycle Bin sends Code Hangar has done. Backups are listed under Backups.");
    // Every control says what it does.
    const controls = [...html.matchAll(/<(button|summary)\b[^>]*>/g)].map((match) => match[0]).filter((tag) => !tag.includes("help-popover"));
    for (const tag of controls) expect(tag).toMatch(/data-help="[^"]{20,}"/);
  });

  it("offers no button and no chips without their callbacks, or without a recorded backup", () => {
    const bare = render();
    expect(bare).not.toContain("Open backup folder");
    expect(bare).not.toContain("Open Recycle Bin");
    expect(bare).not.toContain("Checking where these items are now");
    const noRecordedBackup = render({
      ...withCallbacks,
      mutationActivity: log([{ ...afterBackup, reviewDelete: { ...afterBackup.reviewDelete!, backup: null } }])
    });
    expect(noRecordedBackup).not.toContain("Open backup folder");
    // A backup deleted in Recovery since: the row says so and offers no folder to open.
    const deletedBackup = render({
      ...withCallbacks,
      mutationActivity: log([{ ...afterBackup, reviewDelete: { ...afterBackup.reviewDelete!, backup: { id: 4, folder: "D:\Backups\Payments API", deleted: true } } }])
    });
    expect(deletedBackup).toContain("<strong>Delete after backup · Payments API · 1,240 files · backup deleted since</strong>");
    expect(deletedBackup).not.toContain("Open backup folder");
    // Only a Recycle Bin send has the Recycle Bin button, and a send still running isn't checked.
    const running = render({ ...withCallbacks, mutationActivity: log([{ ...recycled, status: "executing" }]) });
    expect(running).toContain(">Open Recycle Bin</button>");
    expect(running).not.toContain("Checking where these items are now");
    expect(render({ ...withCallbacks, mutationActivity: log([noBackup]) })).not.toContain("Open Recycle Bin");
  });

  it("offers Open backup folder on every backup row", () => {
    const backups = [
      { id: 4, level: "standard", destination: "D:\\Backups\\Payments API", manifestPath: "D:\\Backups\\Payments API\\manifest.json", verified: true, createdAt: "2026-09-25T09:59:00+00:00" },
      { id: 3, level: "standard", destination: "E:\\old", manifestPath: "E:\\old\\manifest.json", verified: false, createdAt: "2026-09-20T09:59:00+00:00" }
    ];
    const html = render({ ...withCallbacks, mutationActivity: log([], backups) });
    expect(html).toContain('aria-label="Open backup folder D:\\Backups\\Payments API"');
    expect(html).toContain('aria-label="Open backup folder E:\\old"');
    expect(html).toContain("Making a backup doesn&#x27;t change your files.");
    expect(render({ mutationActivity: log([], backups) })).not.toContain("Open backup folder");
  });

  it("puts the Recycle Bin chips in words, one place alone or each place with its count", () => {
    expect(recycleStatusChipLabels([{ status: "inRecycleBin", count: 12 }])).toEqual(["In the Recycle Bin"]);
    expect(recycleStatusChipLabels([{ status: "restoredOutside", count: 3 }])).toEqual(["Restored outside Code Hangar"]);
    expect(recycleStatusChipLabels([{ status: "gone", count: 1 }])).toEqual(["No longer in the Recycle Bin"]);
    expect(recycleStatusChipLabels([
      { status: "gone", count: 1 },
      { status: "inRecycleBin", count: 1000 },
      { status: "restoredOutside", count: 2 }
    ])).toEqual(["1,000 in the Recycle Bin", "2 restored outside Code Hangar", "1 no longer in the Recycle Bin"]);
    // Zero, broken or unknown rows are never shown; repeated rows add up.
    expect(recycleStatusChipLabels([
      { status: "inRecycleBin", count: 0 },
      { status: "gone", count: Number.NaN },
      { status: "somewhere" as never, count: 4 },
      { status: "restoredOutside", count: 1 },
      { status: "restoredOutside", count: 2 }
    ])).toEqual(["Restored outside Code Hangar"]);
    expect(recycleStatusChipLabels([])).toEqual([]);
  });

  it("renders the chips, a failed check and the wait without guessing", () => {
    const chips = renderToStaticMarkup(createElement(Fragment, null, recycleChipsView({ state: "ready", counts: [{ status: "inRecycleBin", count: 10 }, { status: "restoredOutside", count: 2 }] })));
    expect(chips).toContain('<span class="signal-chip-list recovery-recycle-chips" aria-label="Where these items are now">');
    expect(chips).toContain('<span class="signal-chip">10 in the Recycle Bin</span>');
    expect(chips).toContain('<span class="signal-chip">2 restored outside Code Hangar</span>');
    const failed = renderToStaticMarkup(createElement(Fragment, null, recycleChipsView({ state: "failed" })));
    expect(failed).toContain("couldn&#x27;t check the Recycle Bin just now. Press Refresh to check again.");
    expect(failed).not.toContain("signal-chip");
    expect(renderToStaticMarkup(createElement(Fragment, null, recycleChipsView(undefined)))).toContain("Checking where these items are now…");
    expect(renderToStaticMarkup(createElement(Fragment, null, recycleChipsView({ state: "ready", counts: [] })))).toBe("");
  });

  it("checks only the finished Recycle Bin sends on screen that sent something, in list order", () => {
    const operations = [
      { id: 1, kind: "recycle", status: "done" },
      { id: 2, kind: "recycle", status: "executing" },
      { id: 3, kind: "delete_no_backup", status: "done" },
      { id: 4, kind: "recycle", status: "stopped", reviewDelete: { mode: "recycleBin" as const, targetRoot: "C:\\p", doneFiles: 0, recycleItems: 0 } },
      { id: 5, kind: "recycle", status: "failed", reviewDelete: { mode: "recycleBin" as const, targetRoot: "C:\\p", doneFiles: 3, recycleItems: 1 } },
      { id: 6, kind: "recycle", status: "interrupted_settled" }
    ];
    expect(recycleSendsToCheck(operations)).toEqual([1, 5, 6]);
  });

  it("turns a refused status check into 'couldn't check', never into a place", async () => {
    const load = vi.fn(async (operationId: number) => [{ status: "inRecycleBin" as const, count: operationId }]);
    await expect(readRecycleChipState(7, load)).resolves.toEqual({ state: "ready", counts: [{ status: "inRecycleBin", count: 7 }] });
    expect(load).toHaveBeenCalledWith(7);
    await expect(readRecycleChipState(7, async () => { throw new Error("status unavailable"); })).resolves.toEqual({ state: "failed" });
  });

  it("reports a refused Open in plain words and changes nothing else", async () => {
    const report = vi.fn();
    await openFromRecovery(async () => undefined, "open the Recycle Bin", report);
    expect(report).not.toHaveBeenCalled();
    await openFromRecovery(() => { throw new Error("Opening the Recycle Bin works only in the Code Hangar app, not in this browser preview."); }, "open the Recycle Bin", report);
    expect(report).toHaveBeenCalledTimes(1);
    expect(report.mock.calls[0][0]).toContain("Recycle Bin");
    expect(report.mock.calls[0][0]).not.toMatch(/undefined|\[object/);
  });

  it("never checks the Recycle Bin while a file action runs, and never from the render itself", () => {
    const loader = vi.fn(async () => []);
    render({ ...withCallbacks, loadRecycleStatus: loader, mutationBusy: true });
    render({ ...withCallbacks, loadRecycleStatus: loader });
    expect(loader).not.toHaveBeenCalled();
    const view = readFileSync(new URL("../views/RecoveryView.tsx", import.meta.url), "utf8");
    const effect = view.slice(view.indexOf("const load = recycleLoaderRef.current;"), view.indexOf("}, [canCheckRecycleBin, mutationActivity, mutationBusy, recycleCheckIds, recycleCheckRound]);"));
    expect(effect).toContain("if (!load || mutationBusy || !recycleCheckIds) return;");
    expect(effect).toContain("if (stopped) return;");
  });

  it("keeps Refresh reachable when a read-only installation could not load its first history", () => {
    const html = render({ mutationAvailable: false, mutationActivity: null, historyError: { cause: new Error("fixture read failed") } });
    expect(html).toContain("load Recovery");
    expect(html).toContain("Press Refresh to try again.");
    expect(html).toContain(">Refresh</span>");
    expect(html).not.toContain("Loading Recovery");
    expect(render({ mutationActivity: null, historyLoading: true })).toContain("Loading Recovery history…");
    expect(html).not.toContain("Nothing here yet");
    expect(html).not.toContain("Up to date");
  });

  it("says in the empty state that deleted files don't come to Recovery", () => {
    expect(recoveryEmptyState(true).detail).toContain("Deleted files don't come here.");
    const empty = render({ mutationActivity: log([]), onOpenReview: () => undefined });
    // Static render precedes the separate saved-versions read.
    expect(empty).not.toContain("Nothing here yet");
    // The read-only edition never says anything about deleting.
    expect(recoveryEmptyState(false).detail).not.toContain("Deleted");
  });

  it("keeps a delete out of the restorable counts and counts a failed one as failed", () => {
    const summary = summarizeRecovery(log([afterBackup, { ...recycled, status: "failed" }, noBackup]), 0);
    expect(summary.restorableNow).toBe(0);
    expect(summary.heldFiles).toBe(0);
    expect(summary.diskActions).toBe(3);
    expect(summary.failedActions).toBe(1);
  });

  it("never shows any second-opinion or AI source words on the Recovery page", () => {
    const view = readFileSync(new URL("../views/RecoveryView.tsx", import.meta.url), "utf8");
    for (const word of ["Second opinion", "Jev", "decision_provider", "DecisionProvider"]) expect(view).not.toContain(word);
  });
});

describe("the startup status line counts the person's projects", () => {
  it("leaves the demo projects out, like the sidebar", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain("const ownProjectCount = loadedProjects.filter((project) => !isDemoProject(project)).length;");
    expect(app).toContain("`${ownProjectCount} projects ready. Pick one to start.`");
    expect(app).toContain("projectCount={projects.filter((project) => !isDemoProject(project)).length}");
  });
});
