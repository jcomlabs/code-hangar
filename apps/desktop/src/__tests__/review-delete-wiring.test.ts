// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { createProgressStallWatch, finalRemoveProgressSignature, PROGRESS_STALL_MS } from "../progressStall";
import type { PendingProjectRemoval } from "../removeProjectDialog";
import type { DeleteSummary, MutationActivityLog, OperationPlan, ProjectSummary, RecoveryOperation, RecoveryPending } from "../types";
import { finishRemovalAfterDelete, reviewDeleteStatusLine, type RemovalAfterDeleteOps } from "../reviewDeleteRemoval";
import {
  deleteTargetFromPlan,
  hasInterruptedDelete,
  interruptedDeletesOnly,
  interruptedDeleteTargetName,
  isReviewDeleteKind,
  REVIEW_DELETE_OPERATION_KINDS
} from "../useReviewDelete";
import { InterruptedDeleteDialog } from "../views/InterruptedDeleteDialog";
import { revealResult } from "../ui";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const app = read("../App.tsx");
const appDialogs = read("../views/AppDialogs.tsx");
const recoveryRequiredDialog = read("../views/RecoveryRequiredDialog.tsx");
const hook = read("../useReviewDelete.ts");
const host = read("../views/DeleteFilesHost.tsx");
const screen9 = read("../views/InterruptedDeleteDialog.tsx");
const deleteFlowRs = read("../../../../crates/hangar-api/src/delete_flow.rs");
const coreRs = read("../../../../crates/hangar-core/src/lib.rs");
const reviewDeleteRs = read("../../../../crates/hangar-mutation/src/review_delete.rs");

const project: ProjectSummary = {
  id: 17, name: "Payments API", path: "C:\\Projects\\Payments API", source: "scan", contextCount: 1,
  pinned: false, scanState: "scanned", scanRootId: 9, isCurrent: false, app: "claude", apps: ["claude"]
} as unknown as ProjectSummary;

const projectTarget: OperationPlan["target"] = { nodeId: 17, projectId: 17, kind: "project", path: project.path, displayName: "Payments API" };

function summary(overrides: Partial<DeleteSummary> = {}): DeleteSummary {
  return {
    operationId: 5, mode: "noBackup", doneFiles: 1240, doneBytes: 2_100_000_000, recycleItems: null,
    kept: [], failed: [], stopped: false, outcomeUnknown: false, folderEmpty: true, folderRemoved: true,
    freedByDrive: [{ drive: "C:", freedBytes: 2_100_000_000 }], backup: null, putBack: null,
    notReached: 0, unreviewedSent: null,
    ...overrides
  };
}

function pending(overrides: Partial<PendingProjectRemoval> = {}): PendingProjectRemoval {
  return { project, rootId: 9, fromApps: true, fromHangar: true, filesAction: "delete", ...overrides };
}

function ops(overrides: Partial<RemovalAfterDeleteOps> = {}) {
  const base = {
    blockCatalogRemovalForDrafts: vi.fn((_ids: readonly number[]) => false),
    removeProjectFromApps: vi.fn(async (_project: ProjectSummary, _armUndo: boolean) => true),
    unregister: vi.fn(async (_pending: PendingProjectRemoval) => undefined),
    clearRemovedProjectWorkspace: vi.fn(),
    setRemovalResult: vi.fn(),
    setMutationMessage: vi.fn(),
    setStatusText: vi.fn(),
    clearPending: vi.fn(),
    describeError: (error: unknown) => (error instanceof Error ? error.message : String(error))
  };
  return Object.assign(base, overrides) as typeof base;
}

describe("Remove… with \"Delete them…\" finishes only after a clean, whole-project delete", () => {
  it("does nothing when no Remove… waits for this delete", async () => {
    for (const [waiting, target] of [
      [null, projectTarget],
      [pending({ filesAction: "move" }), projectTarget],
      [pending({ project: { ...project, id: 18 } }), projectTarget],
      [pending(), { ...projectTarget, kind: "directory", nodeId: 40 }]
    ] as const) {
      const o = ops();
      expect(await finishRemovalAfterDelete(waiting, target, summary(), o)).toEqual({ kind: "none" });
      expect(o.clearPending).not.toHaveBeenCalled();
      expect(o.unregister).not.toHaveBeenCalled();
      expect(o.removeProjectFromApps).not.toHaveBeenCalled();
    }
  });

  it("removes it from its AI apps and from Code Hangar when the folder ended up empty", async () => {
    const o = ops();
    const result = await finishRemovalAfterDelete(pending({ notes: { keepNotes: true, notesCount: 2 } }), projectTarget, summary(), o);
    expect(result).toEqual({ kind: "finished", removedFrom: "your AI apps and from Code Hangar" });
    expect(o.clearPending).toHaveBeenCalledOnce();
    expect(o.removeProjectFromApps).toHaveBeenCalledExactlyOnceWith(project, false);
    expect(o.unregister).toHaveBeenCalledOnce();
    expect(o.clearRemovedProjectWorkspace).toHaveBeenCalledExactlyOnceWith(17);
    expect(o.setRemovalResult).toHaveBeenCalledWith(expect.objectContaining({ filesAction: "delete", filesMoved: 1240, apps: "done", hangar: "done" }));
    expect(o.setStatusText.mock.calls.at(-1)?.[0]).toContain("Payments API: files deleted, removed from its AI apps and removed from Code Hangar.");
  });

  it("keeps it listed, and the Remove… waiting, when items stayed or failed", async () => {
    for (const s of [
      summary({ folderEmpty: false, kept: [{ reason: "private", count: 3, examples: [".env"] }] }),
      summary({ failed: [{ reason: "inUse", count: 2, examples: ["app.log"] }] })
    ]) {
      const o = ops();
      expect(await finishRemovalAfterDelete(pending(), projectTarget, s, o)).toEqual({ kind: "stillWaiting" });
      expect(o.clearPending).not.toHaveBeenCalled();
      expect(o.unregister).not.toHaveBeenCalled();
      expect(o.removeProjectFromApps).not.toHaveBeenCalled();
    }
  });

  it("drops the Remove… when the person stopped, Windows put files back or the outcome is unknown", async () => {
    for (const s of [
      summary({ stopped: true, folderEmpty: false }),
      summary({ outcomeUnknown: true }),
      summary({ mode: "recycleBin", putBack: { item: "build", count: 5 }, folderEmpty: false })
    ]) {
      const o = ops();
      expect(await finishRemovalAfterDelete(pending(), projectTarget, s, o)).toEqual({ kind: "dropped" });
      expect(o.clearPending).toHaveBeenCalledOnce();
      expect(o.unregister).not.toHaveBeenCalled();
      expect(o.removeProjectFromApps).not.toHaveBeenCalled();
      expect(o.setStatusText.mock.calls.at(-1)?.[0]).toBe("Payments API stays in your AI apps and in Code Hangar, because the delete didn't finish. To remove it from its lists, start Remove… again.");
    }
  });

  it("waits for unsaved changes before touching any list", async () => {
    const o = ops({ blockCatalogRemovalForDrafts: vi.fn(() => true) });
    await finishRemovalAfterDelete(pending(), projectTarget, summary(), o);
    expect(o.removeProjectFromApps).not.toHaveBeenCalled();
    expect(o.unregister).not.toHaveBeenCalled();
    expect(o.setRemovalResult).toHaveBeenCalledWith(expect.objectContaining({ apps: "waiting", hangar: "waiting", waitingForUnsaved: true, filesAction: "delete" }));
  });

  it("stays in Code Hangar when removing it from its AI apps fails, and says so", async () => {
    const o = ops({ removeProjectFromApps: vi.fn(async () => false) });
    const result = await finishRemovalAfterDelete(pending(), projectTarget, summary(), o);
    expect(result).toEqual({ kind: "finished", removedFrom: null });
    expect(o.unregister).not.toHaveBeenCalled();
    expect(o.setRemovalResult).toHaveBeenCalledWith(expect.objectContaining({ apps: "failed", hangar: "waiting" }));
    expect(o.setMutationMessage.mock.calls.at(-1)?.[0]).toContain("removing it from its AI apps didn't work");
  });

  it("reports a failed list removal without claiming it happened", async () => {
    const o = ops({ unregister: vi.fn(async () => { throw new Error("database busy"); }) });
    const result = await finishRemovalAfterDelete(pending({ fromApps: false }), projectTarget, summary(), o);
    expect(result).toEqual({ kind: "finished", removedFrom: null });
    expect(o.clearRemovedProjectWorkspace).not.toHaveBeenCalled();
    expect(o.setRemovalResult).toHaveBeenLastCalledWith(expect.objectContaining({ hangar: "failed" }));
    expect(o.setMutationMessage.mock.calls.at(-1)?.[0]).toBe("Payments API's files were deleted, but removing it from Code Hangar didn't work: database busy. Press Remove from lists to try again.");
  });

  it("removes it from its AI apps only, when that is all the person asked", async () => {
    const o = ops();
    expect(await finishRemovalAfterDelete(pending({ fromHangar: false }), projectTarget, summary(), o)).toEqual({ kind: "finished", removedFrom: "your AI apps" });
    expect(o.unregister).not.toHaveBeenCalled();
  });
});

describe("the hook App calls", () => {
  it("names the dialog from the check itself", () => {
    expect(deleteTargetFromPlan({ target: projectTarget } as OperationPlan)).toEqual({ name: "Payments API", kind: "project", path: project.path });
    expect(deleteTargetFromPlan({ target: { ...projectTarget, kind: "directory", displayName: "", path: "C:\\Projects\\Payments API\\build\\" } } as OperationPlan))
      .toEqual({ name: "build", kind: "folder", path: "C:\\Projects\\Payments API\\build\\" });
    expect(deleteTargetFromPlan({ target: { ...projectTarget, kind: "file", displayName: "model.gguf" } } as OperationPlan).kind).toBe("file");
  });

  it("says what happened in the status bar without repeating the card", () => {
    expect(reviewDeleteStatusLine(summary())).toBe("Deleted 1,240 files. The details are in Review & clean.");
    expect(reviewDeleteStatusLine(summary({ mode: "recycleBin", doneFiles: 1 }))).toBe("Sent 1 file to the Recycle Bin. The details are in Review & clean.");
    expect(reviewDeleteStatusLine(summary({ stopped: true }))).toBe("You stopped it. The details are in Review & clean.");
    expect(reviewDeleteStatusLine(summary({ outcomeUnknown: true }))).toContain("Don't start it again.");
    for (const line of [summary(), summary({ stopped: true }), summary({ outcomeUnknown: true }), summary({ putBack: { item: "x", count: 1 } })].map(reviewDeleteStatusLine)) {
      expect(line).not.toMatch(/undo|undid|resume/i);
    }
  });

  it("never sets the page's backup for moving or the last move", () => {
    // The delete's backup stays in the dialog, so the moments after a backup
    // or a move never fire for it (final plan F8/F10).
    expect(hook).not.toMatch(/setMutationBackupId|setLastMutationMove/);
    const call = app.slice(app.indexOf("const reviewDelete = useReviewDelete("), app.indexOf("const runMutationRestoreAll = useCallback"));
    expect(call).not.toMatch(/setMutationBackupId|setLastMutationMove/);
  });

  it("is placed after closeFinalRemoveReview and before runMutationRestoreAll, outside every pinned slice", () => {
    const at = app.indexOf("const reviewDelete = useReviewDelete(");
    expect(at).toBeGreaterThan(app.indexOf("const closeFinalRemoveReview = useCallback"));
    expect(at).toBeLessThan(app.indexOf("const runMutationRestoreAll = useCallback"));
    expect(app.split("useReviewDelete(")).toHaveLength(2);
  });

  it("keeps the dialog and the delete flow out of the main chunk", () => {
    expect(app).toContain('const DeleteFilesHost = lazy(() => import("./views/DeleteFilesHost"));');
    expect(app).toContain('const InterruptedDeleteDialog = lazy(() => import("./views/InterruptedDeleteDialog"));');
    expect(app).not.toMatch(/from "\.\/reviewDeleteFlow"/);
    expect(app).not.toMatch(/from "\.\/views\/DeleteFilesDialog"/);
    expect(hook).not.toMatch(/^import \{[^}]*\} from "\.\/reviewDeleteFlow"/m);
    expect(hook).toContain('import type { ReviewDeleteResultContext } from "./reviewDeleteFlow";');
    // The result wording and the Remove… follow-up load only when a delete reports back.
    expect(hook).toContain('await import("./reviewDeleteRemoval")');
    expect(hook).not.toMatch(/^import \{[^}]*\} from "\.\/reviewDeleteRemoval"/m);
    expect(app).not.toContain("reviewDeleteRemoval");
    // The production wiring: a delete backup never includes private files and says it is for a delete.
    expect(host).toContain("reviewDeleteDepsFromApi(api, backupLevel)");
  });

  it("mounts the dialog at the app level, so a route change never resets a running delete", () => {
    const mount = app.indexOf("<DeleteFilesHost");
    expect(mount).toBeGreaterThan(app.indexOf("</WorkspaceGrid>"));
    const block = app.slice(app.indexOf("{reviewDelete.session ? ("), app.indexOf("{recoveryState?.pending && !recoveryFrozen ? ("));
    expect(block).toContain("progress={mutationProgress}");
    expect(block).toContain("onStop={cancelMutation}");
    // Busy still drives mutationBusy, and the running delete is named for the close guard.
    expect(block).toContain("onBusyChange={onDeleteFilesBusyChange}");
    const handler = app.slice(app.indexOf("const onDeleteFilesBusyChange = useCallback"), app.indexOf("}, [deleteFilesTargetName]);"));
    expect(handler).toContain("setMutationBusy(busy);");
    expect(handler).toContain("`Deleting files from ${deleteFilesTargetName}`");
    expect(block).toContain("onClose={reviewDelete.close}");
    expect(block).not.toMatch(/primaryView|rightPaneView/);
    // The only Second opinion is P2b's: a Delete-context slot per way to delete, and only
    // after a finished cleanup check (AI Connector only; undefined in the Local edition).
    // When a link keeps every file, the slot asks about that link instead .
    expect(block).toContain("secondOpinion={secondOpinionPlanJob ? (mode, links) => deleteSecondOpinionFor(secondOpinionPlanJob, mode, links) : undefined}");
    // The ticked folders kept as one item go with the plain ask too (CH-P2-23).
    expect(app).toContain('return secondOpinionFor({ kind: "reviewDelete", planJobId, mode, unlisted: links.unlisted });');
  });

  it("passes Review & clean what Delete needs, only in editions with file actions", () => {
    const review = app.slice(app.indexOf("<ReviewImpactView"), app.indexOf("/>", app.indexOf("onDismissDeleteResult=")));
    expect(review).toContain("onOpenDelete={mutationAvailable ? () => { reviewDelete.open(); } : undefined}");
    expect(review).toContain("recoveryPending={Boolean(recoveryState?.pending)}");
    expect(review).toContain("lastReviewDelete={reviewDelete.lastRun}");
    expect(review).toContain("api.mutationBackupFolderReveal(backupId)");
    expect(review).toContain("api.mutationRecycleBinOpen()");
    expect(review).toContain("onDismissDeleteResult={reviewDelete.dismissResult}");
    const recovery = app.slice(app.indexOf("<RecoveryView"), app.indexOf("/>", app.indexOf("onOpenRecycleBin={mutationAvailable")));
    for (const prop of ["loadRecycleStatus", "onOpenBackupFolder", "onOpenRecycleBin"]) {
      expect(recovery).toContain(`${prop}={mutationAvailable ?`);
    }
  });

  it("clears the Delete hand-off when the person cancels the removal", () => {
    const cancel = app.slice(app.indexOf("onCancelRemoval={() => {"), app.indexOf("onFinishRemoval="));
    expect(cancel).toContain("disarmDeleteAfterCheck();");
  });
});

describe("Screen 9: an earlier delete didn't finish", () => {
  const op = (kind: string, id = 3, done = 600, total = 1240): RecoveryOperation => ({
    id, kind, status: "executing", createdAt: "2026-09-25T00:00:00Z", totalItems: total, doneItems: done, pendingItems: total - done, failedItems: 0
  });
  const state = (...operations: RecoveryOperation[]): RecoveryPending => ({ enabled: true, pending: true, operations, message: "" });
  const activity = {
    operations: [{ id: 3, kind: "delete_after_backup", status: "executing", createdAt: "", reviewDelete: { mode: "backupThenDelete", targetRoot: "C:\\Projects\\Payments API\\", doneFiles: 600 } }]
  } as unknown as MutationActivityLog;

  it("replaces the undo dialog only when every unfinished action is a delete", () => {
    expect(REVIEW_DELETE_OPERATION_KINDS.every(isReviewDeleteKind)).toBe(true);
    expect(isReviewDeleteKind("quarantine")).toBe(false);
    expect(interruptedDeletesOnly(state(op("delete_no_backup"), op("recycle", 4)))).toBe(true);
    expect(interruptedDeletesOnly(state(op("delete_no_backup"), op("quarantine", 4)))).toBe(false);
    expect(hasInterruptedDelete(state(op("delete_no_backup"), op("quarantine", 4)))).toBe(true);
    expect(interruptedDeletesOnly(null)).toBe(false);
    expect(interruptedDeletesOnly({ ...state(op("recycle")), pending: false })).toBe(false);
  });

  it("names the folder the delete's own record names, never a guess", () => {
    expect(interruptedDeleteTargetName(op("delete_after_backup"), activity)).toBe("Payments API");
    expect(interruptedDeleteTargetName(op("delete_after_backup", 99), activity)).toBe("your project");
    expect(interruptedDeleteTargetName(op("delete_after_backup"), null)).toBe("your project");
  });

  it("offers only Check what was deleted and Decide later, and never undo or resume", () => {
    const html = renderToStaticMarkup(createElement(InterruptedDeleteDialog, {
      operations: [op("delete_after_backup")],
      targetName: (operation: RecoveryOperation) => interruptedDeleteTargetName(operation, activity),
      showTechnical: false, checking: false, onCheck: () => undefined, onLater: () => undefined
    }));
    expect(html).toContain("An earlier delete didn&#x27;t finish");
    expect(html).toContain("Code Hangar was stopped while deleting files from Payments API (600 of 1,240 done; your backup has them). It won&#x27;t delete any more or bring deleted files back.");
    expect(html).toContain("Check what was deleted");
    expect(html).toContain("Decide later");
    expect(html).not.toMatch(/undo|undid|resume|Reference for support/i);
    for (const button of html.match(/<button[^>]*>/g) ?? []) expect(button).toContain("data-help=");
  });

  it("uses the Recycle Bin wording when only sends were interrupted, and shows ids only in Detailed view", () => {
    const html = renderToStaticMarkup(createElement(InterruptedDeleteDialog, {
      operations: [op("recycle", 8, 5, 12)],
      targetName: () => "Payments API",
      showTechnical: true, checking: true, onCheck: () => undefined, onLater: () => undefined
    }));
    expect(html).toContain("An earlier Recycle Bin action didn&#x27;t finish");
    expect(html).toContain("Checking…");
    expect(html).toContain("Reference for support: #8 · recycle");
  });

  it("checks through the recovery decision and reports the backend's own result, never an undo count", () => {
    const mount = app.slice(app.indexOf("interruptedDeletesOnly(recoveryState) ? ("), app.indexOf("<RecoveryRequiredDialog", app.indexOf("interruptedDeletesOnly(recoveryState) ? (")));
    expect(mount).toContain('onCheck={() => void resolveRecovery("rollback")}');
    expect(mount).toContain("setStatusText(INTERRUPTED_DELETE_LATER);");
    const resolve = app.slice(app.indexOf("const resolveRecovery = useCallback"), app.indexOf("const freezeRecovery = useCallback"));
    const checked = resolve.slice(resolve.indexOf("if (result.recoveredOperations === 0 && result.rolledBackItems === 0)"), resolve.indexOf("} else {"));
    expect(checked).toContain("setStatusText(result.message);");
    expect(checked).not.toContain("put back.)");
    expect(checked).not.toContain("result.recoveredOperations} unfinished action");
    expect(screen9).not.toMatch(/Second opinion|Jev|decision_provider/);
  });

  it("names the new kinds in the undo dialog and says a delete is only checked", () => {
    const dialog = recoveryRequiredDialog.slice(recoveryRequiredDialog.indexOf("function unfinishedActionLabel"));
    expect(dialog).toContain('case "delete_after_backup":');
    expect(dialog).toContain('case "delete_no_backup":');
    expect(dialog).toContain('case "recycle":');
    expect(dialog).toContain("is only checked, never undone");
  });
});

describe("the wire shapes the hook reads are the ones the Rust commands send", () => {
  const rustFields = (source: string, struct: string) => {
    const start = source.indexOf(`pub struct ${struct} {`);
    if (start < 0) throw new Error(`missing ${struct}`);
    const body = source.slice(start, source.indexOf("\n}", start));
    return [...body.matchAll(/pub (\w+):/g)].map((match) => match[1].replace(/_(\w)/g, (_all, letter: string) => letter.toUpperCase()));
  };

  it("reads only DeleteSummary fields that mutation_delete_start returns", () => {
    const fields = rustFields(deleteFlowRs, "DeleteSummary");
    for (const field of ["mode", "doneFiles", "stopped", "outcomeUnknown", "folderEmpty", "folderRemoved", "failed", "putBack", "backup", "kept", "recycleItems", "freedByDrive", "operationId"]) {
      expect(fields).toContain(field);
    }
    expect(Object.keys(summary()).sort()).toEqual([...fields].sort());
  });

  it("recognizes exactly the operation kinds the engine writes", () => {
    const body = reviewDeleteRs.slice(reviewDeleteRs.indexOf("pub const OPERATION_KIND_DELETE_AFTER_BACKUP"), reviewDeleteRs.indexOf("pub const REVIEW_DELETE_OPERATION_KINDS"));
    const kinds = [...body.matchAll(/: &str = "([a-z_]+)";/g)].map((match) => match[1]);
    expect([...kinds].sort()).toEqual([...REVIEW_DELETE_OPERATION_KINDS].sort());
  });

  it("names a Screen 9 target from the Past-actions field hangar-core sends", () => {
    expect(rustFields(coreRs, "ReviewDeleteActivity")).toContain("targetRoot");
    expect(rustFields(coreRs, "RecoveryOperation")).toEqual(expect.arrayContaining(["id", "kind", "doneItems", "totalItems"]));
  });
});

describe("adaptive permanent-delete polling", () => {
  it("never calls a slow batch that keeps moving unknown", () => {
    let now = 0;
    const watch = createProgressStallWatch(PROGRESS_STALL_MS, () => now);
    // Twenty minutes, one file every 100 seconds.
    for (let completed = 0; completed < 12; completed += 1) {
      for (let tick = 0; tick < 250; tick += 1) {
        now += 400;
        expect(watch.observe(finalRemoveProgressSignature({ batchId: "b", phase: "deleting", total: 12, completed, currentPath: `f${completed}` }))).toBe(false);
      }
    }
    expect(now).toBeGreaterThan(PROGRESS_STALL_MS * 6);
  });

  it("stops following only after three minutes with exactly the same progress", () => {
    let now = 0;
    const watch = createProgressStallWatch(PROGRESS_STALL_MS, () => now);
    const same = finalRemoveProgressSignature({ batchId: "b", phase: "deleting", total: 12, completed: 4, currentPath: "f4" });
    expect(watch.observe(same)).toBe(false);
    now += PROGRESS_STALL_MS - 1;
    expect(watch.observe(same)).toBe(false);
    now += 1;
    expect(watch.observe(same)).toBe(true);
    // A phase change alone is progress.
    expect(watch.observe(finalRemoveProgressSignature({ batchId: "b", phase: "cleaningDirs", total: 12, completed: 4, currentPath: "f4" }))).toBe(false);
  });

  it("replaces the fixed 600-poll limit in both permanent-delete loops", () => {
    const run = app.slice(app.indexOf("const runFinalRemoveBatch = useCallback"), app.indexOf("const closeFinalRemoveReview = useCallback"));
    expect(run).not.toContain("attempt < 600");
    expect(run.split("createProgressStallWatch()")).toHaveLength(3);
    expect(run.split("finalRemoveProgressSignature(status.progress)").length).toBeGreaterThanOrEqual(3);
    // The unknown state still follows the loop that gave up.
    expect(run.indexOf("setFinalRemoveExecutionUnknown(true);")).toBeGreaterThan(run.indexOf("if (!completedResult)"));
  });
});

describe("ConfirmActionDialog takes an optional extra slot and nothing else", () => {
  it("renders extra under the message without letting the tick or the buttons read it", () => {
    const dialog = appDialogs.slice(appDialogs.indexOf("function ConfirmActionDialog("), appDialogs.indexOf("function CommandDialog("));
    expect(dialog).toContain("extra?: ReactNode;");
    expect(dialog).toContain('<div className="confirm-action-extra">{extra}</div>');
    expect(dialog).toContain("disabled={needsAcknowledgement && !acknowledged}");
    for (const button of dialog.match(/<button[\s\S]*?<\/button>/g) ?? []) expect(button).not.toContain("extra");
    expect(dialog.slice(dialog.indexOf("{needsAcknowledgement ? ("))).not.toContain("extra");
    // No new callback between requestConfirm and resolveConfirm.
    const confirm = app.slice(app.indexOf("const requestConfirm = useCallback"), app.indexOf("const resolveConfirm = useCallback"));
    expect(confirm.match(/useCallback/g)).toHaveLength(1);
  });
});

describe("a delete or move result scrolls into view", () => {
  const review = read("../views/ReviewImpactView.tsx");

  it("reveals a new delete or move result, not one already there when the page opens", () => {
    expect(review).toContain("useRevealNewResult(lastReviewDelete, deleteResultRef);");
    expect(review).toContain("useRevealNewResult(lastMutationMove, moveResultRef);");
    expect(review).toContain("<div ref={deleteResultRef} className={`free-space-card review-delete-result ${deleteOutcome.tone}`}");
    expect(review).toContain('<div ref={moveResultRef} className={`mutation-completion${moveOutcome.stopped ? " stopped" : ""}`}');
    expect(review).toContain("if (result && result !== seen.current) revealResult(ref.current);");
  });

  it("scrolls smoothly unless Windows or Code Hangar reduces motion", () => {
    const matchMedia = vi.fn(() => ({ matches: false }));
    vi.stubGlobal("window", { matchMedia });
    try {
      const plain = { scrollIntoView: vi.fn(), closest: vi.fn(() => null) };
      revealResult(plain as unknown as HTMLElement);
      expect(plain.scrollIntoView).toHaveBeenCalledWith({ block: "nearest", behavior: "smooth" });

      const appReduced = { scrollIntoView: vi.fn(), closest: vi.fn(() => ({})) };
      revealResult(appReduced as unknown as HTMLElement);
      expect(appReduced.closest).toHaveBeenCalledWith('[data-reduce-motion="true"]');
      expect(appReduced.scrollIntoView).toHaveBeenCalledWith({ block: "nearest", behavior: "auto" });

      matchMedia.mockReturnValue({ matches: true });
      const osReduced = { scrollIntoView: vi.fn(), closest: vi.fn(() => null) };
      revealResult(osReduced as unknown as HTMLElement);
      expect(osReduced.scrollIntoView).toHaveBeenCalledWith({ block: "nearest", behavior: "auto" });
      expect(() => revealResult(null)).not.toThrow();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
