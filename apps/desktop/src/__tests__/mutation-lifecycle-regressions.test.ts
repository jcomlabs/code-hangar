// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import { refreshCompletedMutationViews } from "../mutationFeedback";
import { backupDisclosure, moveConfirmation, mutationMoveCompletionMessage } from "../interactionFeedback";
import { canFinishProjectRemoval, listRemovalOutcomeNote, projectRemovalAppNames, type ListRemovalChoice } from "../removeProjectDialog";
import { displayLocalPath } from "../ui";
import * as backendMessage from "../backendMessage";
import { restoredProjectScanNote } from "../restoredProjectScan";
import { fileNameForWrite } from "../editLifecycle";
import { moveActivityLabel, moveScopeFileCount } from "../useNativeCloseGuard";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
// App callbacks put backend errors into plain words with the real presenter.
const BACKEND_MESSAGE_BINDINGS: Record<string, unknown> = { ...backendMessage };
const review = readFileSync(new URL("../views/ReviewImpactView.tsx", import.meta.url), "utf8");

// Exercise the actual bounded App callbacks without mounting the rest of the desktop,
// opening native dialogs, invoking IPC, or duplicating their async implementation.
function appCallback<T>(name: string, nextName: string, bindings: Record<string, unknown>): T {
  const start = app.indexOf(`const ${name} = useCallback`);
  const end = app.indexOf(`const ${nextName} = useCallback`, start);
  if (start < 0 || end < 0) throw new Error(`Missing callback boundary for ${name}`);
  const { outputText } = ts.transpileModule(app.slice(start, end), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
  });
  // Every running backup, move, restore or delete is named for the close guard;
  // a harness that doesn't check that label gets a silent setter and the real file-name helper.
  // The same goes for the Windows-question phase, the file tree's move marks and
  // the refresh after a restore: silent unless a harness checks them.
  const scope = {
    ...BACKEND_MESSAGE_BINDINGS,
    setRunningMutation: () => undefined,
    fileNameForWrite,
    moveActivityLabel,
    moveScopeFileCount,
    awaitWindowsAnswer: () => undefined,
    windowsCallReturned: () => undefined,
    markTreeAfterMove: async () => undefined,
    afterRestoreSent: () => undefined,
    setFoldersActionError: () => undefined,
    ...bindings
  };
  const create = new Function(...Object.keys(scope), "useCallback", `${outputText}\nreturn ${name};`);
  return create(...Object.values(scope), (callback: unknown) => callback) as T;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

describe("a temporary folder look only opens Review after a complete scan", () => {
  it("keeps the current project on screen when a folder report arrives after navigation", async () => {
    const reply = deferred<{ rootId: number; rootNodeId: number; path: string; owners: never[]; isOrphan: boolean }>();
    const report = { rootId: 8, rootNodeId: 31, path: "C:\\Example", owners: [] as never[], isOrphan: true };
    const bindings = {
      api: { investigateFolder: vi.fn(async () => ({ jobId: "scan", rootId: 8 })), investigationReport: () => reply.promise },
      performanceMode: "balanced", shellOpenIntentGenerationRef: { current: 1 },
      waitForShellOpenScan: vi.fn(async () => ({ state: "completed" })), setAddProjectsVisible: vi.fn(),
      setStatusText: vi.fn(), setInvestigation: vi.fn(), setInvestigationBusy: vi.fn(),
      setSelectedProjectId: vi.fn(), setPlanTargetNode: vi.fn(), showReview: vi.fn(), buildPreviewPlan: vi.fn(),
      openInvestigationReview: vi.fn(), showMoment: vi.fn(), investigationRunRef: { current: 0 }
    };
    const run = appCallback<(path: string) => Promise<void>>("runInvestigate", "addInvestigationToProjects", bindings);
    const pending = run(report.path);
    bindings.shellOpenIntentGenerationRef.current++;
    reply.resolve(report);
    await pending;
    expect(bindings.showReview).not.toHaveBeenCalled();
    expect(bindings.openInvestigationReview).not.toHaveBeenCalled();
    expect(bindings.setSelectedProjectId).not.toHaveBeenCalled();
    expect(bindings.setInvestigation).toHaveBeenCalledWith(report);
  });
  it.each(["completed", "failed", "cancelled", "partial"])("handles a %s scan before using its report", async (state) => {
    const status = { state, partial: state === "partial", error: state === "failed" ? "Fixture read failure" : null, message: state };
    const report = { path: "C:\\example", rootId: 9, rootNodeId: 31, owners: [], isOrphan: true };
    const api = {
      investigateFolder: vi.fn(async () => ({ jobId: "example-look", rootId: 9 })),
      scanStatus: vi.fn(async () => status),
      investigationReport: vi.fn(async () => report)
    };
    const bindings = { api, performanceMode: "balanced", waitForShellOpenScan: vi.fn(async () => status),
      shellOpenIntentGenerationRef: { current: 0 }, investigationRunRef: { current: 0 }, showMoment: vi.fn(), openInvestigationReview: vi.fn(),
      setScanStatus: vi.fn(), setInvestigationBusy: vi.fn(), setAddProjectsVisible: vi.fn(), setInvestigation: vi.fn(),
      setSelectedProjectId: vi.fn(), setPlanTargetNode: vi.fn(), setStatusText: vi.fn(), showReview: vi.fn(), buildPreviewPlan: vi.fn() };
    const run = appCallback<(path: string) => Promise<void>>("runInvestigate", "addInvestigationToProjects", bindings);
    await run(report.path);
    if (state === "completed") {
      expect(api.investigationReport).toHaveBeenCalledExactlyOnceWith(9);
      expect(bindings.setInvestigation).toHaveBeenCalledWith(report);
      expect(bindings.openInvestigationReview).toHaveBeenCalledExactlyOnceWith(report);
    } else {
      expect(api.investigationReport).not.toHaveBeenCalled();
      expect(bindings.openInvestigationReview).not.toHaveBeenCalled();
      expect(bindings.showReview).not.toHaveBeenCalled();
      expect(bindings.buildPreviewPlan).not.toHaveBeenCalled();
      expect(bindings.setSelectedProjectId).not.toHaveBeenCalled();
      expect(bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringMatching(state === "failed" ? /Fixture read failure/i : state === "partial" ? /part|incomplete/i : /stopped|cancelled/i));
    }
    expect(bindings.setInvestigationBusy).toHaveBeenLastCalledWith(false);
  });

  it("opens the chosen folder through normal project selection and checks that folder", () => {
    const bindings = { selectProject: vi.fn(), setPlanTargetNode: vi.fn(), showReview: vi.fn(), buildPreviewPlan: vi.fn() };
    const open = appCallback<(report: { rootNodeId: number | null; path: string }) => void>("openInvestigationReview", "runInvestigate", bindings);
    open({ rootNodeId: null, path: "missing" });
    expect(bindings.showReview).not.toHaveBeenCalled();
    open({ rootNodeId: 31, path: "registered" });
    expect(bindings.selectProject).toHaveBeenCalledExactlyOnceWith(31);
    expect(bindings.setPlanTargetNode).toHaveBeenCalledExactlyOnceWith({ nodeId: 31, label: "registered", kind: "project" });
    expect(bindings.buildPreviewPlan).toHaveBeenCalledExactlyOnceWith(31);
  });

  it.each([false, true])("handles an existing project as registered (left the screen: %s)", async (left) => {
    const report = { rootId: 8, rootNodeId: 25, path: "Registered", owners: [{ relation: "same-path" }], isOrphan: false };
    const reply = deferred<typeof report>();
    const bindings = {
      api: { investigateFolder: async () => ({ jobId: "registered", rootId: 8 }), investigationReport: () => reply.promise },
      performanceMode: "balanced", shellOpenIntentGenerationRef: { current: 0 }, investigationRunRef: { current: 0 },
      waitForShellOpenScan: async () => ({ state: "completed" }), setAddProjectsVisible: vi.fn(),
      setInvestigationBusy: vi.fn(), setInvestigation: vi.fn(), setStatusText: vi.fn(), openInvestigationReview: vi.fn(), showMoment: vi.fn()
    };
    const run = appCallback<(path: string) => Promise<void>>("runInvestigate", "addInvestigationToProjects", bindings);
    const pending = run(report.path);
    if (left) bindings.shellOpenIntentGenerationRef.current++;
    reply.resolve(report);
    await pending;
    expect(bindings.setInvestigation).toHaveBeenCalledExactlyOnceWith(null);
    expect(bindings.setStatusText).toHaveBeenCalledWith(expect.stringContaining("already in your projects"));
    if (left) {
      expect(bindings.openInvestigationReview).not.toHaveBeenCalled();
      bindings.showMoment.mock.calls[0][0].action.run();
    }
    expect(bindings.openInvestigationReview).toHaveBeenCalledExactlyOnceWith(report);
  });

  it("keeps a temporary report available to retry adding its folder", async () => {
    const report = { rootId: 8, path: "Example" };
    const other = { rootId: 9, path: "Another" };
    const addViewerFolderToProjects = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    const setInvestigation = vi.fn();
    const add = appCallback<() => Promise<void>>("addInvestigationToProjects", "discardCurrentInvestigation", {
      investigation: report, addViewerFolderToProjects, setInvestigation
    });
    await add();
    expect(setInvestigation).not.toHaveBeenCalled();
    await add();
    const clear = setInvestigation.mock.calls[0][0];
    expect(clear(report)).toBeNull();
    expect(clear(other)).toBe(other);
  });

  it.each([31, 42])("only closes the cleanup check for the discarded folder (selected project %d)", async (selected) => {
    const report = { rootId: 8, rootNodeId: 31, path: "Example" };
    const reply = deferred<void>();
    const bindings = {
      investigation: report, api: { discardInvestigation: vi.fn(() => reply.promise) }, requestConfirm: async () => true,
      selectedProjectIdRef: { current: 31 }, setInvestigation: vi.fn(), setSelectedProjectId: vi.fn(),
      setPlanTargetNode: vi.fn(), setOperationPlan: vi.fn(), setRiskReport: vi.fn(), setMutationBackupId: vi.fn(), setStatusText: vi.fn()
    };
    const close = appCallback<() => Promise<void>>("discardCurrentInvestigation", "toggleRoot", bindings);
    const pending = close();
    bindings.selectedProjectIdRef.current = selected;
    reply.resolve();
    await pending;
    expect(bindings.api.discardInvestigation).toHaveBeenCalledExactlyOnceWith(8);
    expect(bindings.setInvestigation.mock.calls[0][0](report)).toBeNull();
    for (const clear of [bindings.setSelectedProjectId, bindings.setPlanTargetNode, bindings.setOperationPlan, bindings.setRiskReport, bindings.setMutationBackupId]) {
      if (selected === 31) expect(clear).toHaveBeenCalledExactlyOnceWith(null);
      else expect(clear).not.toHaveBeenCalled();
    }
  });
});

describe("entering Recovery after a mutation", () => {
  it("clears transient operation feedback when the selected review target changes", () => {
    const start = app.indexOf("  useLayoutEffect(() => {", app.indexOf("const reviewTargetNodeId ="));
    const end = app.indexOf("  const activeOperationPlan =", start);
    const { outputText } = ts.transpileModule(app.slice(start, end), {
      compilerOptions: { target: ts.ScriptTarget.ES2022 }
    });
    const clear = vi.fn();
    const effect = vi.fn((callback: () => void, dependencies: unknown[]) => {
      expect(dependencies).toEqual([18]);
      callback();
    });
    new Function("useLayoutEffect", "setMutationMessage", "reviewTargetNodeId", outputText)(effect, clear, 18);
    expect(clear).toHaveBeenCalledExactlyOnceWith(null);
  });

  it("refreshes both history and cleanup eligibility instead of retaining the startup preview", () => {
    const bindings = {
      invalidateShellOpenIntent: vi.fn(),
      pushWorkspaceRoute: vi.fn(),
      setPrimaryView: vi.fn(),
      setRightPaneView: vi.fn(),
      setStatusText: vi.fn(),
      workspaceRouteStatusText: vi.fn(() => "Recovery opened"),
      refreshRecoveryData: vi.fn(async () => true)
    };
    appCallback<() => void>("showRecovery", "showSettings", bindings)();
    expect(bindings.setPrimaryView).toHaveBeenCalledWith("recovery");
    expect(bindings.refreshRecoveryData).toHaveBeenCalledOnce();
  });
});

function backupHarness() {
  const result = { verified: true, backupId: 91, totalBytes: 20, itemCount: 1, manifestPath: "synthetic-manifest" };
  const bindings = {
    activeOperationPlan: { target: { nodeId: 17, displayName: "Project A" }, targetFingerprint: "fingerprint-a" },
    mutationBusy: false,
    mutationReviewScopeRef: { current: {} as object | null },
    mutationIncludeProtected: false,
    mutationBackupLevel: "standard",
    mutationAllowSameVolume: false,
    setLastMutationStep: vi.fn(),
    setMutationBusy: vi.fn(),
    setMutationMessage: vi.fn(),
    setMutationBackupId: vi.fn(),
    setStatusText: vi.fn(),
    formatBytes: (bytes: number) => `${bytes} B`,
    backupDisclosure,
    requestConfirm: vi.fn(async (_message: string, _options?: unknown) => true),
    refreshMutationActivity: vi.fn(async () => undefined),
    api: {
      mutationPreviewProtected: vi.fn(async (): Promise<{ protected: string[]; reparse: string[] }> => ({ protected: [], reparse: [] })),
      pickFolder: vi.fn(async (): Promise<string | null> => "synthetic-destination"),
      // Back up… asks for its own one-use permission; there is no separate unlock.
      mutationTokenIssue: vi.fn(async (_action: string) => ({ token: "synthetic-one-use" })),
      mutationBackupStart: vi.fn(async (..._args: unknown[]) => result)
    }
  };
  return { bindings, result, run: () => appCallback<() => Promise<void>>("runMutationBackup", "removeProjectFromApps", bindings)() };
}

describe("a backup waits for its Windows answer before it says it's copying", () => {
  it("shows the waiting line first and hands over the copying line for after the answer", async () => {
    const h = backupHarness();
    const order: string[] = [];
    Object.assign(h.bindings as Record<string, unknown>, {
      awaitWindowsAnswer: vi.fn((waiting: string, after: string | null) => { order.push(`wait:${waiting}`, `then:${after}`); }),
      windowsCallReturned: vi.fn(() => { order.push("returned"); })
    });
    h.bindings.api.mutationBackupStart.mockImplementation(async () => { order.push("backup"); return h.result; });
    await h.run();
    expect(order).toEqual([
      "wait:Waiting for your answer in Windows. Nothing is copied until you answer the Windows question.",
      "then:Backing up: copying the files and checking every copy. Your originals stay where they are…",
      "backup",
      "returned"
    ]);
    // Never "copying" before the person answered in Windows.
    expect(h.bindings.setMutationMessage).not.toHaveBeenCalledWith(expect.stringContaining("Backing up: copying"));
  });
});

describe("backup proof stays bound to its committed review", () => {
  it("reports cancellation as a terminal outcome without granting verified proof", async () => {
    const h = backupHarness();
    const detail = "You stopped the backup. Your originals stayed where they are. The partial copies left in synthetic-destination are not a backup, so choose an empty folder next time.";
    h.bindings.api.mutationBackupStart.mockRejectedValue(`operation cancelled: ${detail}`);
    await h.run();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(detail);
    // A stopped backup is never a backup: say where the partial copies are and
    // that the next backup needs an empty folder.
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith("You stopped the backup. Your originals stayed where they are. The partial copies in synthetic-destination aren't a backup, so use an empty folder next time.");
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("keeps genuine read failures distinct and clears the stopping footer", async () => {
    const h = backupHarness();
    h.bindings.api.mutationBackupStart.mockRejectedValue("file read error: unavailable source");
    await h.run();
    // A real failure reads as a failure (never as a cancel), in plain words without the plumbing prefix.
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith("Couldn't back up: unavailable source. Your originals stay where they are.");
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith("The backup didn't finish, so moving stays off. Read the message before trying again.");
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
  });

  it.each([
    "Files changed since the cleanup check, so Code Hangar didn't start this. Nothing changed. Press Check again, then back up again.",
    "The files to back up and move changed since the cleanup check, so Code Hangar didn't start this. Nothing changed. Press Check again, then back up again.",
    "This cleanup check no longer matches what Code Hangar has on record for this item, so nothing was backed up or moved. Press Check again, then try once more."
  ])("unlinks an earlier backup when a second backup is refused as out of date, so Check again works: %s", async (refusal) => {
    // Check again stays disabled while a backup is linked (ReviewImpactView
    // calculateDisabled). A refusal that asks for Check again must bring it back,
    // or the next step it names is a dead end.
    const h = backupHarness();
    h.bindings.api.mutationBackupStart.mockRejectedValue(refusal);
    await h.run();
    expect(h.bindings.setMutationBackupId).toHaveBeenCalledExactlyOnceWith(null);
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Press Check again"));
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  // The real app always lists the private files first (mutationIncludeProtected
  // is true and has no setter), and that list runs the same checks as the backup.
  // So on the common path the "Press Check again" refusal comes from the list,
  // not from the backup, and it must unlink the earlier backup just the same.
  it.each([
    "Files changed since the cleanup check, so Code Hangar didn't start this. Nothing changed. Press Check again, then back up again.",
    "The link check hasn't finished, so Code Hangar can't tell yet what else uses these files. Nothing changed. Let the scan finish, then press Check again.",
    "Some folders here weren't fully scanned, so the cleanup check isn't complete. Nothing changed. Re-scan the project, then press Check again.",
    "Code Hangar hasn't finished working out the sizes and links of every folder here. Nothing changed. Let the scan finish, then press Check again."
  ])("unlinks an earlier backup when the private-files list is refused as out of date (real app path): %s", async (refusal) => {
    const h = backupHarness();
    h.bindings.mutationIncludeProtected = true;
    h.bindings.api.mutationPreviewProtected.mockRejectedValue(refusal);
    await h.run();
    expect(h.bindings.setMutationBackupId).toHaveBeenCalledExactlyOnceWith(null);
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringMatching(/press Check again/i));
    expect(h.bindings.api.pickFolder).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationBackupStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("keeps a linked backup when the private-files list fails for a reason unrelated to the check", async () => {
    const h = backupHarness();
    h.bindings.mutationIncludeProtected = true;
    h.bindings.api.mutationPreviewProtected.mockRejectedValue("Not enough free space for this backup: it needs about 5.0 GB and that drive has 1.0 GB free. Nothing was copied. Choose a folder on a drive with more space.");
    await h.run();
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationBackupStart).not.toHaveBeenCalled();
  });

  it("leaves a newer check's backup alone when the private-files refusal arrives after the check changed", async () => {
    const h = backupHarness();
    h.bindings.mutationIncludeProtected = true;
    h.bindings.api.mutationPreviewProtected.mockImplementation(async () => {
      h.bindings.mutationReviewScopeRef.current = {};
      throw "Files changed since the cleanup check, so Code Hangar didn't start this. Nothing changed. Press Check again, then back up again.";
    });
    await h.run();
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationBackupStart).not.toHaveBeenCalled();
  });

  it("keeps a linked backup when the refusal has nothing to do with the check", async () => {
    const h = backupHarness();
    h.bindings.api.mutationBackupStart.mockRejectedValue("Not enough free space for this backup: it needs about 5.0 GB and that drive has 1.0 GB free. Nothing was copied. Choose a folder on a drive with more space.");
    await h.run();
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
  });

  it("leaves a newer check's backup alone when the refusal arrives after the check changed", async () => {
    const h = backupHarness();
    h.bindings.api.mutationBackupStart.mockImplementation(async () => {
      h.bindings.mutationReviewScopeRef.current = {};
      throw "Files changed since the cleanup check, so Code Hangar didn't start this. Nothing changed. Press Check again, then back up again.";
    });
    await h.run();
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
  });
  it("rejects late proof after programmatic scope navigation, while retaining the real backup outcome", async () => {
    const h = backupHarness();
    const pending = deferred<typeof h.result>();
    h.bindings.api.mutationBackupStart.mockImplementation(() => pending.promise);
    const run = h.run();
    // The permission is asked for first, so wait for the dispatch itself.
    await vi.waitFor(() => expect(h.bindings.api.mutationBackupStart).toHaveBeenCalledOnce());
    // Even A -> B -> A is a fresh committed scope object, not the initiating scope.
    h.bindings.mutationReviewScopeRef.current = {};
    pending.resolve(h.result);
    await run;
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenCalledWith(expect.stringContaining("can't be used to move files here"));
    expect(h.bindings.refreshMutationActivity).toHaveBeenCalledOnce();
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("accepts verified proof only when the initiating review is still current", async () => {
    const h = backupHarness();
    await h.run();
    expect(h.bindings.setMutationBackupId).toHaveBeenCalledExactlyOnceWith(91);
    // One press, one fresh one-use permission, spent on this backup only.
    expect(h.bindings.api.mutationTokenIssue).toHaveBeenCalledExactlyOnceWith("enter_mutation_mode");
    expect(h.bindings.api.mutationBackupStart.mock.calls[0].at(-1)).toBe("synthetic-one-use");
  });

  it("asks for no permission and copies nothing when the folder picker is closed", async () => {
    const h = backupHarness();
    h.bindings.api.pickFolder.mockResolvedValue(null);
    await h.run();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationBackupStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(null);
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("reports a refused permission before anything is copied", async () => {
    const h = backupHarness();
    h.bindings.api.mutationTokenIssue.mockRejectedValue(new Error("too many outstanding confirmation grants"));
    await h.run();
    expect(h.bindings.api.mutationBackupStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Couldn't start the backup"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Nothing was copied."));
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("warns about private files and links before the picker, and a cancel there copies nothing", async () => {
    const h = backupHarness();
    h.bindings.mutationIncludeProtected = true;
    h.bindings.api.mutationPreviewProtected.mockResolvedValue({ protected: [".env"], reparse: ["node_modules/.bin"] });
    h.bindings.requestConfirm.mockResolvedValue(false);
    await h.run();
    const [message, options] = h.bindings.requestConfirm.mock.calls[0];
    expect(message).toContain("Anyone who can open the backup folder can read it");
    expect(message).toContain("It never follows them, but they may stop the move later");
    expect(options).toMatchObject({ tone: "danger", acknowledgeLabel: "I understand the backup folder will contain these private files." });
    expect(h.bindings.api.pickFolder).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith("Backup cancelled. Nothing was copied, moved or deleted.");
  });

  it("aborts before dispatch if scope changes during destination selection", async () => {
    const h = backupHarness();
    const picker = deferred<string | null>();
    h.bindings.api.pickFolder.mockImplementation(() => picker.promise);
    const run = h.run();
    h.bindings.mutationReviewScopeRef.current = null;
    picker.resolve("synthetic-destination");
    await run;
    expect(h.bindings.api.mutationBackupStart).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("aborts a stale protected-content preview before opening its confirmation or picker", async () => {
    const h = backupHarness();
    h.bindings.mutationIncludeProtected = true;
    const preview = deferred<{ protected: never[]; reparse: never[] }>();
    h.bindings.api.mutationPreviewProtected.mockImplementation(() => preview.promise);
    const run = h.run();
    expect(h.bindings.setMutationBusy).toHaveBeenCalledWith(true);
    h.bindings.mutationReviewScopeRef.current = {};
    preview.resolve({ protected: [], reparse: [] });
    await run;
    expect(h.bindings.api.pickFolder).not.toHaveBeenCalled();
    expect(h.bindings.requestConfirm).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationBackupStart).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
  });

  it("contains a picker failure without consuming an undispatched token or leaving busy stuck", async () => {
    const h = backupHarness();
    h.bindings.api.pickFolder.mockRejectedValue(new Error("picker unavailable"));
    await expect(h.run()).resolves.toBeUndefined();
    expect(h.bindings.api.mutationBackupStart).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenCalledWith("Couldn't back up: picker unavailable. Your originals stay where they are.");
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("does not reinterpret a completed backup as failed when history cannot refresh", async () => {
    const h = backupHarness();
    h.bindings.refreshMutationActivity.mockRejectedValue(new Error("history busy"));
    await h.run();
    expect(h.bindings.setMutationBackupId).toHaveBeenCalledExactlyOnceWith(91);
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Backup #91 done: every copy checked"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("history busy"));
  });

  it("renews proof scope at commit and makes target controls unavailable while busy", () => {
    const scope = app.slice(app.indexOf("const mutationReviewScopeRef"), app.indexOf("const selectedProjectOverlapWarning"));
    expect(scope).toContain("useLayoutEffect");
    expect(scope).toContain("activeOperationPlan.target.nodeId");
    expect(scope).toContain("activeOperationPlan.targetFingerprint");
    expect(scope).toContain("mutationIncludeProtected");
    expect(scope).toContain('primaryView === "review"');
    expect(scope).toContain("mutationReviewScopeKey ? {} : null");
    // Busy still disables both target controls; the already-active one is also
    // disabled, so pressing it can never silently drop a backup linked to the check.
    expect(review).toContain("disabled={mutationBusy || !selectedProjectId || wholeProjectActive}");
    expect(review).toContain("disabled={mutationBusy || !preview || openFileActive}");
    // Was `|| hasExportablePreview`, which blocked a reload whenever any review
    // existed. The protection it was really providing is narrower — a reload
    // renews the scope and discards a verified backup bound to it — and stating
    // it that way removes the dead end where a stale plan could not be rebuilt.
    expect(review).toContain("const calculateDisabled = mutationBusy || planLoading || backupBound");
    expect(review).toContain("const backupBound = mutationBackupId !== null");
  });
});

describe("every way into Review & clean starts the read-only cleanup check", () => {
  // Runs the real App effect: arriving starts the check once per target, which
  // changes nothing; Stop is respected, and a running action is never interrupted.
  function harness() {
    const ref = { current: null as string | null };
    const buildPreviewPlan = vi.fn();
    const start = app.indexOf("  const reviewAutoCheckKeyRef");
    const end = app.indexOf("]);", start) + 3;
    if (start < 0) throw new Error("Missing Review & clean auto-check");
    const { outputText } = ts.transpileModule(app.slice(start, end), {
      compilerOptions: { target: ts.ScriptTarget.ES2022 }
    });
    const render = (state: Record<string, unknown>) => new Function("useRef", "useEffect", "buildPreviewPlan", ...Object.keys(state), outputText)(
      () => ref, (callback: () => void) => callback(), buildPreviewPlan, ...Object.values(state)
    );
    return { render, buildPreviewPlan };
  }
  const base = {
    primaryView: "review", planTargetNode: null as { nodeId: number; label: string; kind: string } | null, selectedProjectId: 17,
    reviewCheckRequest: 0, planLoading: false, planJobId: null as string | null, mutationBusy: false, activeOperationPlan: null as unknown,
    planInFlightTargetRef: { current: null as number | null }
  };

  it("checks once on arrival, not again after a Stop, and again for a new target or a fresh request", () => {
    const h = harness();
    h.render(base);
    expect(h.buildPreviewPlan).toHaveBeenCalledExactlyOnceWith(17);
    h.render(base);
    expect(h.buildPreviewPlan).toHaveBeenCalledOnce();
    const file = { nodeId: 40, label: "model.gguf", kind: "file" };
    h.render({ ...base, planTargetNode: file });
    expect(h.buildPreviewPlan).toHaveBeenLastCalledWith(40);
    h.render({ ...base, planTargetNode: file, reviewCheckRequest: 1 });
    expect(h.buildPreviewPlan).toHaveBeenCalledTimes(3);
  });

  it("never starts while a check, a backup or a move runs, or when this target is already checked", () => {
    for (const blocked of [{ planLoading: true }, { planJobId: "job-1" }, { mutationBusy: true }, { activeOperationPlan: { target: { nodeId: 17 } } }]) {
      const h = harness();
      h.render({ ...base, ...blocked });
      expect(h.buildPreviewPlan).not.toHaveBeenCalled();
    }
  });

  it("checks the new target once a check of another target ends, instead of leaving it unchecked", () => {
    // Review & clean opened for a file while the whole-project check (17) still runs.
    const h = harness();
    const file = { nodeId: 40, label: "model.gguf", kind: "file" };
    const running = { current: 17 as number | null };
    h.render({ ...base, planTargetNode: file, planLoading: true, planJobId: "job-17", planInFlightTargetRef: running });
    expect(h.buildPreviewPlan).not.toHaveBeenCalled();
    h.render({ ...base, planTargetNode: file, planInFlightTargetRef: running });
    expect(h.buildPreviewPlan).toHaveBeenCalledExactlyOnceWith(40);
  });

  it("still respects Stop for the same target, and checks after a backup or move ends", () => {
    const h = harness();
    const running = { current: 17 as number | null };
    h.render({ ...base, planLoading: true, planJobId: "job-17", planInFlightTargetRef: running });
    // The person pressed Stop: the check of this target ended and does not restart.
    h.render({ ...base, planInFlightTargetRef: running });
    expect(h.buildPreviewPlan).not.toHaveBeenCalled();

    const busy = harness();
    busy.render({ ...base, mutationBusy: true });
    expect(busy.buildPreviewPlan).not.toHaveBeenCalled();
    busy.render(base);
    expect(busy.buildPreviewPlan).toHaveBeenCalledExactlyOnceWith(17);
  });

  it("stops a running check of another target instead of refusing the new one", () => {
    const body = app.slice(app.indexOf("const buildPreviewPlan = useCallback"), app.indexOf("const cancelPreviewPlan = useCallback"));
    expect(body).toContain("planInFlightTargetRef.current !== targetNodeId");
    expect(body).toContain("void api.operationPlanCancel(planJobId)");
    expect(body).toContain("planInFlightTargetRef.current = targetNodeId;");
    expect(body.indexOf("planInFlightTargetRef.current = targetNodeId;")).toBeLessThan(body.indexOf("setPlanLoading(true);"));
  });

  it("forgets the arrival when the person leaves, so coming back checks again", () => {
    const h = harness();
    h.render(base);
    h.render({ ...base, primaryView: "project" });
    h.render(base);
    expect(h.buildPreviewPlan).toHaveBeenCalledTimes(2);
  });
});

describe("the moment after a backup offers the move safely", () => {
  function momentHarness(view: string) {
    const start = app.indexOf("  const announcedBackupRef = useRef");
    const end = app.indexOf("  const announcedMoveRef = useRef", start);
    if (start < 0 || end < 0) throw new Error("Missing backup-moment boundary");
    const { outputText } = ts.transpileModule(app.slice(start, end), {
      compilerOptions: { target: ts.ScriptTarget.ES2022 }
    });
    const bindings = {
      useRef: (value: unknown) => ({ current: value }),
      useEffect: (callback: () => void) => callback(),
      mutationBackupId: 91,
      showMoment: vi.fn((_moment: unknown) => 7),
      dismissMoment: vi.fn(),
      showReview: vi.fn(),
      setMutationMessage: vi.fn(),
      setLastMutationStep: vi.fn(),
      primaryViewRef: { current: view },
      runMutationMoveRef: { current: vi.fn(async () => undefined) }
    };
    new Function(...Object.keys(bindings), outputText)(...Object.values(bindings));
    const moment = bindings.showMoment.mock.calls[0]?.[0] as { action: { label: string; run: () => void } };
    return { bindings, moment };
  }

  it("starts the move only from Review & clean, where its refusals can be seen", () => {
    const h = momentHarness("review");
    expect(h.moment.action.label).toBe("Move to recovery folder…");
    h.moment.action.run();
    expect(h.bindings.runMutationMoveRef.current).toHaveBeenCalledOnce();
    expect(h.bindings.showReview).not.toHaveBeenCalled();
  });

  it("goes back to Review & clean instead of moving when the person has left it", () => {
    const h = momentHarness("recovery");
    h.moment.action.run();
    expect(h.bindings.runMutationMoveRef.current).not.toHaveBeenCalled();
    expect(h.bindings.showReview).toHaveBeenCalledOnce();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Back up again, then move. Nothing was moved."));
    // The refusal is about the move, so Review & clean shows it under the move step.
    expect(h.bindings.setLastMutationStep).toHaveBeenLastCalledWith("move");
  });

  it("closes its offer once a move uses the backup or the check unlinks it", () => {
    // Live test 13 Oct: the stale "Move to recovery folder…" offer stayed above the
    // move's own Open Recovery moment, where a click meant for Open Recovery could land.
    const start = app.indexOf("  const announcedBackupRef = useRef");
    const end = app.indexOf("  const announcedMoveRef = useRef", start);
    const { outputText } = ts.transpileModule(app.slice(start, end).replace(/\bmutationBackupId\b/g, "state.mutationBackupId"), {
      compilerOptions: { target: ts.ScriptTarget.ES2022 }
    });
    const effects: (() => void)[] = [];
    const bindings = {
      useRef: (value: unknown) => ({ current: value }),
      useEffect: (callback: () => void) => { effects.push(callback); },
      state: { mutationBackupId: 91 as number | null },
      showMoment: vi.fn((_moment: unknown) => 7),
      dismissMoment: vi.fn(),
      showReview: vi.fn(),
      setMutationMessage: vi.fn(),
      setLastMutationStep: vi.fn(),
      primaryViewRef: { current: "review" },
      runMutationMoveRef: { current: vi.fn(async () => undefined) }
    };
    new Function(...Object.keys(bindings), outputText)(...Object.values(bindings));
    effects.forEach((effect) => effect());
    expect(bindings.showMoment).toHaveBeenCalledOnce();
    expect(bindings.dismissMoment).not.toHaveBeenCalled();
    bindings.state.mutationBackupId = null;
    effects.forEach((effect) => effect());
    expect(bindings.dismissMoment).toHaveBeenCalledExactlyOnceWith(7);
    expect(bindings.showMoment).toHaveBeenCalledOnce();
  });

  it("puts every message of a backup or a move under its own step, whatever started it", () => {
    // runMutationBackup and runMutationMove record their step before any refusal,
    // so the moment and the command palette place messages like the step buttons.
    const backup = app.slice(app.indexOf("const runMutationBackup = useCallback"), app.indexOf("const removeProjectFromApps = useCallback"));
    const move = app.slice(app.indexOf("const runMutationMove = useCallback"), app.indexOf("const runMutationRestore = useCallback"));
    expect(backup.indexOf('setLastMutationStep("backup");')).toBeGreaterThan(0);
    expect(backup.indexOf('setLastMutationStep("backup");')).toBeLessThan(backup.indexOf("setMutationMessage("));
    expect(move.indexOf('setLastMutationStep("move");')).toBeGreaterThan(0);
    expect(move.indexOf('setLastMutationStep("move");')).toBeLessThan(move.indexOf("setMutationMessage("));
    expect(app).toContain("lastMutationStep={lastMutationStep}");
    expect(review).toContain('const messageStep: FreeSpaceStep | null = lastMutationStep ?? (moveOutcome ? "move" : null);');
  });
});

describe("Remove from lists after a move", () => {
  function finishHarness(selected: number) {
    const start = app.indexOf("  const finishProjectRemoval = useCallback");
    const end = app.indexOf("  // Each finished step of Free up space names the next one.", start);
    if (start < 0 || end < 0) throw new Error("Missing finishProjectRemoval boundary");
    const { outputText } = ts.transpileModule(app.slice(start, end), {
      compilerOptions: { target: ts.ScriptTarget.ES2022 }
    });
    const current = { project: { id: 17, name: "Project A" }, rootId: 9, filesMoved: 2, apps: "done", hangar: "waiting", notes: { keepNotes: true, notesCount: 0 } };
    const bindings = {
      ...BACKEND_MESSAGE_BINDINGS,
      removalResult: current,
      removalFinishing: false,
      blockCatalogRemovalForDrafts: vi.fn(() => false),
      removeProjectFromApps: vi.fn(async () => true),
      setRemovalResult: vi.fn(),
      setRemovalFinishing: vi.fn(),
      setStatusText: vi.fn(),
      setProjects: vi.fn(),
      setProjectsFromCache: vi.fn(),
      refreshSideData: vi.fn(async () => undefined),
      refreshCompletedMutationViews,
      listRemovalOutcomeNote,
      clearRemovedProjectWorkspace: vi.fn(),
      api: { rootsUnregister: vi.fn(async () => undefined), projectsUnregister: vi.fn(async () => undefined), projectsList: vi.fn(async () => []) }
    };
    const run = new Function(...Object.keys(bindings), "useCallback", `${outputText}\nreturn finishProjectRemoval;`)(
      ...Object.values(bindings), (callback: unknown) => callback
    ) as () => Promise<void>;
    return { bindings, run, selected };
  }

  it("clears the workspace of the project it just removed", async () => {
    const h = finishHarness(17);
    await h.run();
    expect(h.bindings.api.rootsUnregister).toHaveBeenCalledExactlyOnceWith(9, true);
    expect(h.bindings.clearRemovedProjectWorkspace).toHaveBeenCalledExactlyOnceWith(17);
    expect(h.bindings.setRemovalResult).toHaveBeenLastCalledWith(expect.objectContaining({ hangar: "done" }));
  });

  it("resets exactly what removing the selected project from the sidebar resets, and keeps Review & clean open", () => {
    const helper = app.slice(app.indexOf("const clearRemovedProjectWorkspace = useCallback"), app.indexOf("const runMutationBackup = useCallback"));
    expect(helper).toContain("if (selectedProjectIdRef.current !== projectId) return;");
    for (const reset of ["beginProject(null);", "setSelectedProjectId(null);", "setTabs([]);", "setPreview(null);", "setPlanTargetNode(null);", "setOperationPlan(null);", "setPlanJobId(null);", "setPlanLoading(false);", "setBackStack([]);", "setForwardStack([]);"]) {
      expect(helper, reset).toContain(reset);
    }
    // The removal checklist stays in view: no route change here.
    expect(helper).not.toContain("setPrimaryView(");
    // With nothing selected, Review & clean offers the way back to Projects.
    expect(app).toContain("Back to Projects");
  });
});

describe("confirmations never wait forever", () => {
  it("answers a replaced confirmation as cancelled", async () => {
    type Request = { message: string; resolve: (ok: boolean) => void } | null;
    const dialog: { open: Request } = { open: null };
    const setConfirmRequest = vi.fn((update: unknown) => {
      dialog.open = typeof update === "function" ? (update as (current: Request) => Request)(dialog.open) : update as Request;
    });
    const requestConfirm = appCallback<(message: string, options?: unknown) => Promise<boolean>>("requestConfirm", "resolveConfirm", { setConfirmRequest });
    const first = requestConfirm("first");
    const second = requestConfirm("second");
    // The action waiting on the first dialog stops instead of holding the busy state.
    await expect(first).resolves.toBe(false);
    expect(dialog.open?.message).toBe("second");
    dialog.open?.resolve(true);
    await expect(second).resolves.toBe(true);
  });
});

describe("a rejected holding move can already have disk effects", () => {
  function setup() {
    const pending = { project: { id: 17 }, rootId: 9, fromApps: true, fromHangar: true };
    const bindings = {
      activeOperationPlan: { target: { nodeId: 17, kind: "project", path: "C:\\synthetic\\A", displayName: "A" }, items: [{ path: "C:\\synthetic\\A" }] },
      mutationBackupId: 91,
      mutationBusy: false,
      mutationIncludeProtected: false,
      blockCatalogRemovalForDrafts: vi.fn(() => false),
      pendingPostMoveUnregister: { current: pending as typeof pending | null },
      setMutationBusy: vi.fn(),
      setLastMutationMove: vi.fn(),
      setLastMutationStep: vi.fn(),
      clearRemovedProjectWorkspace: vi.fn(),
      setMutationMessage: vi.fn(),
      setMutationBackupId: vi.fn(),
      setStatusText: vi.fn(),
      setProjects: vi.fn(),
      setProjectsFromCache: vi.fn(),
      setPendingRemovalNotice: vi.fn(),
      setRemovalResult: vi.fn(),
      moveConfirmation,
      mutationMoveCompletionMessage,
      projectRemovalAppNames,
      requestConfirm: vi.fn(async (_message: string, _options?: unknown) => true),
      refreshMutationActivity: vi.fn(async () => undefined),
      refreshSideData: vi.fn(async () => undefined),
      refreshCompletedMutationViews,
      canFinishProjectRemoval: vi.fn(() => false),
      removeProjectFromApps: vi.fn(async () => true),
      // The Second opinion shown in the move's confirmation (none in these runs).
      moveSecondOpinion: undefined,
      api: {
        pickFolder: vi.fn(async () => "synthetic-holding"),
        // Read-only check of the picked folder, before the confirmation.
        mutationRecoveryFolderCheck: vi.fn(async (..._args: unknown[]): Promise<void> => undefined),
        // Move to recovery folder… asks for its own one-use permission.
        mutationTokenIssue: vi.fn(async (_action: string) => ({ token: "synthetic-one-use" })),
        mutationMoveStart: vi.fn(async (..._args: unknown[]): Promise<{ operationId: string; moved: number; skipped: number; failed: number; cancelled?: boolean; notReached?: number; returnedToOrigin?: number }> => { throw new Error("residual proof failed after journaled moves"); }),
        projectsList: vi.fn(async () => []),
        rootsUnregister: vi.fn(),
        projectsUnregister: vi.fn()
      }
    };
    return { bindings, run: () => appCallback<() => Promise<void>>("runMutationMove", "runMutationRestore", bindings)() };
  }

  it("stops pointing at the project once the move removed it from Code Hangar", async () => {
    const h = setup();
    h.bindings.canFinishProjectRemoval.mockReturnValue(true);
    h.bindings.api.mutationMoveStart.mockResolvedValue({ operationId: "synthetic-op", moved: 2, skipped: 0, failed: 0 });
    await h.run();
    expect(h.bindings.api.rootsUnregister).toHaveBeenCalledOnce();
    expect(h.bindings.setRemovalResult).toHaveBeenLastCalledWith(expect.objectContaining({ hangar: "done" }));
    // Back to <project>, the tabs and Check again no longer act on the removed project.
    expect(h.bindings.clearRemovedProjectWorkspace).toHaveBeenCalledExactlyOnceWith(17);
  });

  it("binds the completed move banner to the initiating review target", async () => {
    const h = setup();
    const result = { operationId: "synthetic-op", moved: 2, skipped: 0, failed: 0 };
    h.bindings.api.mutationMoveStart.mockResolvedValue(result);
    await h.run();
    expect(h.bindings.setLastMutationMove).toHaveBeenLastCalledWith({ ...result, targetNodeId: 17 });
    const expression = app.match(/lastMutationMove=\{([^\n]+)\}/)?.[1];
    expect(expression).toBeTruthy();
    const displayed = new Function("lastMutationMove", "reviewTargetNodeId", `return ${expression};`);
    const scoped = { ...result, targetNodeId: 17 };
    expect(displayed(scoped, 17)).toBe(scoped);
    expect(displayed(scoped, 18)).toBeNull();
    expect(displayed(null, 17)).toBeNull();
  });

  it("names the running move for the close guard", async () => {
    const h = setup();
    const setRunningMutation = vi.fn();
    (h.bindings as Record<string, unknown>).setRunningMutation = setRunningMutation;
    await h.run();
    // Named for what it is, never "1 item" for a whole folder.
    expect(setRunningMutation).toHaveBeenCalledWith({ label: "Moving the project A to Recovery", startedAt: expect.any(Number), task: "move" });
  });

  it("names a folder move with the files the move confirmation counted", async () => {
    const h = setup();
    const setRunningMutation = vi.fn();
    (h.bindings as Record<string, unknown>).setRunningMutation = setRunningMutation;
    (h.bindings as Record<string, unknown>).activeOperationPlan = {
      target: { nodeId: 21, projectId: 4, kind: "directory", path: "C:\\synthetic\\A\\movebatch", displayName: "movebatch" },
      items: [{ path: "C:\\synthetic\\A\\movebatch" }],
      mutationScope: { fileCount: 38, fileBytes: 7_700_000, protectedFileCount: 2, protectedFileBytes: 10, retainedCount: 0, retainedPaths: [] }
    };
    (h.bindings as Record<string, unknown>).mutationIncludeProtected = true;
    (h.bindings as Record<string, unknown>).retainedItemsPhrase = () => "";
    await h.run();
    expect(setRunningMutation).toHaveBeenCalledWith({ label: "Moving the folder movebatch (40 files) to Recovery", startedAt: expect.any(Number), task: "move" });
  });

  it("waits for the Windows answer before saying the files are moving, and marks the file tree afterwards", async () => {
    const h = setup();
    const order: string[] = [];
    const awaitWindowsAnswer = vi.fn((waiting: string, after: string | null) => { order.push(`wait:${waiting}|${after}`); });
    const windowsCallReturned = vi.fn(() => { order.push("returned"); });
    const markTreeAfterMove = vi.fn(async () => undefined);
    Object.assign(h.bindings as Record<string, unknown>, { awaitWindowsAnswer, windowsCallReturned, markTreeAfterMove });
    h.bindings.api.mutationMoveStart.mockImplementation(async () => {
      order.push("move");
      return { operationId: "synthetic-op", moved: 1, skipped: 0, failed: 0, entries: [] };
    });
    await h.run();
    expect(order).toEqual([
      "wait:Waiting for your answer in Windows. Nothing is moved until you answer the Windows question.|Moving the files to the recovery folder…",
      "move",
      "returned"
    ]);
    expect(markTreeAfterMove).toHaveBeenCalledOnce();
  });

  it("reports a stopped move as stopped, never as a finished move", async () => {
    const h = setup();
    // The real rule: only a complete, unstopped whole-project move may finish a removal.
    h.bindings.canFinishProjectRemoval.mockImplementation(canFinishProjectRemoval as never);
    h.bindings.api.mutationMoveStart.mockResolvedValue({ operationId: "synthetic-op", moved: 3, skipped: 0, failed: 0, cancelled: true, notReached: 5, returnedToOrigin: 3 });
    await h.run();
    const message = h.bindings.setMutationMessage.mock.calls.map((call) => String(call[0])).find((text) => text.includes("You stopped the move"));
    expect(message).toBeDefined();
    expect(message).toContain("3 files are back in the project");
    expect(message).toContain("5 files were never touched");
    expect(message).not.toContain("Moved 3 files to the recovery folder");
    expect(h.bindings.setStatusText).toHaveBeenCalledWith(expect.stringContaining("You stopped the move. Nothing was lost"));
    // A stopped move never finishes a pending "Remove project".
    expect(h.bindings.api.rootsUnregister).not.toHaveBeenCalled();
  });

  it("says where the files go and what it costs before the move, and asks for the specific consequence", async () => {
    const h = setup();
    h.bindings.requestConfirm.mockResolvedValue(false);
    await h.run();
    const [message, options] = h.bindings.requestConfirm.mock.calls[0];
    expect(message).toContain("From: C:\\synthetic\\A");
    expect(message).toContain("To: synthetic-holding");
    expect(message).toContain("Backup: #91");
    expect(message).toContain("Nothing is deleted, and you can restore everything from Recovery.");
    expect(message).toContain("Code Hangar moves files only within one drive, so this frees no space yet.");
    expect(options).toMatchObject({ tone: "danger", acknowledgeLabel: "I understand these files will leave the project folder." });
    // Cancelling the confirmation spends no permission and moves nothing.
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationMoveStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith("Move cancelled. Nothing changed.");
  });

  it("names the drive consequence of a move within the project's drive", async () => {
    const h = setup();
    h.bindings.api.pickFolder.mockResolvedValue("C:\\synthetic-holding");
    h.bindings.requestConfirm.mockResolvedValue(false);
    await h.run();
    expect(h.bindings.api.mutationRecoveryFolderCheck).toHaveBeenCalledExactlyOnceWith(h.bindings.activeOperationPlan, "C:\\synthetic-holding");
    const [message] = h.bindings.requestConfirm.mock.calls[0];
    expect(message).toContain("From: C:\\synthetic\\A");
    expect(message).toContain("To: C:\\synthetic-holding");
    expect(message).toContain("The recovery folder is on the same drive (C:), so this frees no space yet.");
    expect(message).not.toMatch(/should be freed/);
    expect(h.bindings.api.mutationMoveStart).not.toHaveBeenCalled();
  });

  // Native QA 2026-09-24: a recovery folder on D: for a project on C: failed
  // every file inside the move and reset the card to "Back up". It is now
  // refused as soon as it's picked: no confirmation, no permission spent,
  // nothing moved, and the backup stays ready.
  it("refuses a recovery folder on another drive at pick time and keeps the backup", async () => {
    const h = setup();
    h.bindings.api.pickFolder.mockResolvedValue("D:\\CodeHangarQA\\recovery");
    h.bindings.api.mutationRecoveryFolderCheck.mockRejectedValue(
      "The recovery folder D:\\CodeHangarQA\\recovery is on a different drive from the files you're moving. Code Hangar moves files only within one drive for now. A move to another drive would make new copies without some Windows details, such as permissions. A restore couldn't bring those back. Nothing was moved. Choose a recovery folder on the same drive as the project."
    );
    await h.run();
    expect(h.bindings.requestConfirm).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationMoveStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBusy).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
    expect(h.bindings.pendingPostMoveUnregister.current).not.toBeNull();
    const message = String(h.bindings.setMutationMessage.mock.calls.at(-1)?.[0]);
    expect(message).toContain("Couldn't use that folder: the recovery folder is on a different drive from the project.");
    expect(message).toContain("Nothing was moved.");
    expect(message).toContain("Your backup is still ready.");
    expect(message).toContain("Choose a recovery folder on the same drive as the project.");
    expect(message).not.toContain("Some files may already have moved");
  });

  it("keeps the backup ready when the move ran but moved nothing", async () => {
    const h = setup();
    h.bindings.api.mutationMoveStart.mockRejectedValue(
      "Nothing was moved: 5 files couldn't be moved and 0 were skipped, so the project stays in your lists. Your files are still in the project, so the same backup can be used to try again. Reason for the first file: cross-volume quarantine/restore is disabled until metadata-complete backup exists"
    );
    await h.run();
    expect(h.bindings.api.mutationMoveStart).toHaveBeenCalledOnce();
    expect(h.bindings.setMutationBackupId).not.toHaveBeenCalled();
    const message = String(h.bindings.setMutationMessage.mock.calls.at(-1)?.[0]);
    expect(message).toContain("Nothing was moved: 5 files couldn't be moved.");
    expect(message).toContain("your backup is still ready");
    expect(message).toContain("Choose a folder on the same drive as the files.");
    expect(message).toContain("No AI app or Code Hangar list was changed.");
    expect(message).not.toContain("Some files may already have moved");
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith("Nothing was moved. Your backup is still ready.");
    // The earlier removal intent is still dropped: the person starts Remove… again.
    expect(h.bindings.pendingPostMoveUnregister.current).toBeNull();
    expect(h.bindings.api.rootsUnregister).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("moves nothing when the permission for this move is refused", async () => {
    const h = setup();
    h.bindings.api.mutationTokenIssue.mockRejectedValue(new Error("too many outstanding confirmation grants"));
    await h.run();
    expect(h.bindings.api.mutationMoveStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Couldn't start the move"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Nothing was moved."));
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("moves nothing while a backup or another move is running, whatever started it", async () => {
    // The Move button is disabled while busy, but the moment after a backup
    // also calls this, and it draws above dialogs. The handler has to refuse.
    const h = setup();
    h.bindings.mutationBusy = true;
    await h.run();
    expect(h.bindings.api.pickFolder).not.toHaveBeenCalled();
    expect(h.bindings.requestConfirm).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationMoveStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBusy).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Another backup or move is running"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Nothing was moved."));
  });

  it("clears retry readiness and old intent, refreshes recovery, and performs no listing cleanup", async () => {
    const h = setup();
    h.bindings.refreshMutationActivity.mockRejectedValue(new Error("history temporarily busy"));
    await expect(h.run()).resolves.toBeUndefined();
    expect(h.bindings.api.mutationTokenIssue).toHaveBeenCalledOnce();
    expect(h.bindings.setMutationBackupId).toHaveBeenCalledExactlyOnceWith(null);
    expect(h.bindings.pendingPostMoveUnregister.current).toBeNull();
    expect(h.bindings.removeProjectFromApps).not.toHaveBeenCalled();
    expect(h.bindings.api.rootsUnregister).not.toHaveBeenCalled();
    expect(h.bindings.api.projectsUnregister).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationMoveStart).toHaveBeenCalledOnce();
    expect(h.bindings.refreshSideData).toHaveBeenCalledOnce();
    expect(h.bindings.api.projectsList).toHaveBeenCalledOnce();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Some files may already have moved"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Open Recovery to see what moved"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("No AI app or Code Hangar list was changed"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("history temporarily busy"));
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("does not erase a different removal intent created after dispatch", async () => {
    const h = setup();
    const newer = { project: { id: 18 }, rootId: 10, fromApps: false, fromHangar: true };
    h.bindings.api.mutationMoveStart.mockImplementation(async () => {
      h.bindings.pendingPostMoveUnregister.current = newer;
      throw new Error("old move response failed");
    });
    await h.run();
    expect(h.bindings.pendingPostMoveUnregister.current).toBe(newer);
    expect(h.bindings.removeProjectFromApps).not.toHaveBeenCalled();
  });

  it("does not enter a combined disk removal while its catalog drafts are pending", async () => {
    const h = setup();
    h.bindings.blockCatalogRemovalForDrafts.mockReturnValue(true);
    await h.run();
    expect(h.bindings.api.pickFolder).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationMoveStart).not.toHaveBeenCalled();
  });

  it("rechecks drafts created during the disk confirmation before submitting a move", async () => {
    const h = setup();
    h.bindings.requestConfirm.mockImplementation(async () => {
      h.bindings.blockCatalogRemovalForDrafts.mockReturnValue(true);
      return true;
    });
    await h.run();
    expect(h.bindings.api.mutationMoveStart).not.toHaveBeenCalled();
    expect(h.bindings.api.rootsUnregister).not.toHaveBeenCalled();
  });

  it("retains the catalog and app listings if a draft appeared while the confirmed move was running", async () => {
    const h = setup();
    h.bindings.canFinishProjectRemoval.mockReturnValue(true);
    h.bindings.api.mutationMoveStart.mockImplementation(async () => {
      h.bindings.blockCatalogRemovalForDrafts.mockReturnValue(true);
      return { operationId: "synthetic-op", moved: 1, skipped: 0, failed: 0 };
    });
    await h.run();
    expect(h.bindings.api.rootsUnregister).not.toHaveBeenCalled();
    expect(h.bindings.removeProjectFromApps).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenCalledWith(expect.stringContaining("still listed in your AI apps and in Code Hangar because it has unsaved changes"));
    expect(h.bindings.setRemovalResult).toHaveBeenCalledWith(expect.objectContaining({ apps: "waiting", hangar: "waiting", waitingForUnsaved: true }));
    expect(h.bindings.refreshSideData).toHaveBeenCalledOnce();
  });

  it("rechecks at the catalog command after asynchronous AI-app cleanup", async () => {
    const h = setup();
    h.bindings.canFinishProjectRemoval.mockReturnValue(true);
    h.bindings.api.mutationMoveStart.mockResolvedValue({ operationId: "synthetic-op", moved: 1, skipped: 0, failed: 0 });
    h.bindings.removeProjectFromApps.mockImplementation(async () => {
      h.bindings.blockCatalogRemovalForDrafts.mockReturnValue(true);
      return true;
    });
    await h.run();
    expect(h.bindings.removeProjectFromApps).toHaveBeenCalledOnce();
    expect(h.bindings.api.rootsUnregister).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenCalledWith(expect.stringContaining("and it was removed from its AI apps"));
    expect(h.bindings.setMutationMessage).toHaveBeenCalledWith(expect.stringContaining("still in Code Hangar because it has unsaved changes"));
    expect(h.bindings.setRemovalResult).toHaveBeenCalledWith(expect.objectContaining({ apps: "done", hangar: "waiting" }));
  });

  it("does not apply an abandoned project's draft guard to a different move target", async () => {
    const h = setup();
    h.bindings.activeOperationPlan.target.nodeId = 99;
    h.bindings.blockCatalogRemovalForDrafts.mockReturnValue(true);
    await h.run();
    expect(h.bindings.blockCatalogRemovalForDrafts).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationMoveStart).toHaveBeenCalledOnce();
    expect(h.bindings.api.rootsUnregister).not.toHaveBeenCalled();
  });
});

describe.each([
  ["unregisterRoot", "resetAllProjects", "rootsUnregister", "Removed"],
  ["removeOrphanProject", "confirmRemoveProject", "projectsUnregister", "Removed"]
])("%s records removal independently of rendering refresh", (name, nextName, command, successWord) => {
  function setup() {
    const project = { id: 17, name: "Project A", path: "C:\\synthetic\\A", scanRootId: 9 };
    const bindings = {
      rootIsScanning: () => false,
      roots: [{ id: 9, path: project.path }],
      projects: [project],
      selectedProjectId: 99,
      selectedProjectIdRef: { current: 99 as number | null },
      planJobId: null,
      showDemoProjects: false,
      normalizeProjectRootPath: (path: string) => path,
      blockCatalogRemovalForDrafts: vi.fn(() => false),
      requestConfirm: vi.fn(async () => true),
      // Remove from Code Hangar asks what happens to the notes and comments.
      requestListRemoval: vi.fn(async (_message: string, _projectId: number | null): Promise<ListRemovalChoice | null> => ({ keepNotes: true, notesCount: 2 })),
      listRemovalOutcomeNote,
      setStatusText: vi.fn(),
      setRoots: vi.fn(),
      setProjects: vi.fn(),
      setProjectsFromCache: vi.fn(),
      setSelectedProjectId: vi.fn(),
      beginProject: vi.fn(),
      visibleProjects: (projects: unknown[]) => projects,
      yieldToUi: async () => undefined,
      refreshSideData: vi.fn(async () => undefined),
      refreshCompletedMutationViews,
      api: {
        rootsUnregister: vi.fn(async () => undefined),
        projectsUnregister: vi.fn(async () => undefined),
        projectsList: vi.fn(async (): Promise<unknown[]> => [])
      }
    };
    const run = (alreadyConfirmed = true, notes?: ListRemovalChoice) => appCallback<(target: unknown, options: { alreadyConfirmed: boolean; notes?: ListRemovalChoice }) => Promise<void>>(name, nextName, bindings)(name === "unregisterRoot" ? 9 : project, { alreadyConfirmed, notes });
    return { bindings, run };
  }

  it.each([[true, true], [false, true], [true, false], [false, false]])("respects the current workspace after removal (succeeded=%s, opened another project=%s)", async (succeeds, switched) => {
    const h = setup();
    h.bindings.selectedProjectId = 17;
    h.bindings.selectedProjectIdRef.current = 17;
    const wait = deferred<void>();
    const started = deferred<void>();
    const setter = vi.fn();
    Object.assign(h.bindings, {
      selectionSeq: { current: 1 }, manualPreviewClearProjectRef: { current: null },
      setFolderExplanation: setter, setRelationships: setter, setRelationshipsMembership: setter, setRelationshipsLoading: setter,
      setFileOrphanLoading: setter, setPlanTargetNode: setter, setOperationPlan: setter, setRiskReport: setter, setPlanJobId: setter,
      setPlanJobStatus: setter, setPlanLoading: setter, setPreview: setter, setTabs: setter, setBackStack: setter,
      setForwardStack: setter, setPrimaryView: setter, setRightPaneView: setter
    });
    h.bindings.api[command as "rootsUnregister" | "projectsUnregister"].mockImplementation(async () => {
      started.resolve(); await wait.promise;
      if (!succeeds) throw new Error("Fixture kept the original project");
    });
    h.bindings.api.projectsList.mockResolvedValue(succeeds ? [{ id: 23 }, { id: 99 }] : [{ id: 17 }, { id: 23 }, { id: 99 }]);
    const removing = h.run();
    await started.promise;
    if (switched) h.bindings.selectedProjectIdRef.current = 99;
    wait.resolve();
    await removing;
    expect(h.bindings.setProjects).toHaveBeenCalledTimes(2);
    const selected = switched ? [[null]] : [[null], [succeeds ? 23 : 17]];
    expect(h.bindings.beginProject.mock.calls).toEqual(selected);
    expect(h.bindings.setSelectedProjectId.mock.calls).toEqual(selected);
  });

  it("keeps confirmed success when project list and sidebar refresh both fail", async () => {
    const h = setup();
    h.bindings.api.projectsList.mockRejectedValue(new Error("list unavailable"));
    h.bindings.refreshSideData.mockRejectedValue(new Error("sidebar unavailable"));
    await expect(h.run()).resolves.toBeUndefined();
    expect(h.bindings.api[command as "rootsUnregister" | "projectsUnregister"]).toHaveBeenCalledOnce();
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining(successWord));
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("Part of the screen didn't update"));
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("That doesn't change the result above."));
    expect(h.bindings.setStatusText.mock.calls.flat().join(" ")).not.toContain("failed:");
    expect(h.bindings.setStatusText.mock.calls.flat().join(" ")).not.toContain("Couldn't remove");
    expect(h.bindings.refreshSideData).toHaveBeenCalledOnce();
  });

  it("preserves the actual unregister failure even when recovery refresh also fails", async () => {
    const h = setup();
    h.bindings.api[command as "rootsUnregister" | "projectsUnregister"].mockRejectedValue(new Error("mutation refused"));
    h.bindings.api.projectsList.mockRejectedValue(new Error("list unavailable"));
    await expect(h.run()).resolves.toBeUndefined();
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("Couldn't remove"));
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("from Code Hangar: mutation refused"));
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("list unavailable"));
    expect(h.bindings.refreshSideData).toHaveBeenCalledOnce();
  });

  it("blocks even an already-confirmed removal before optimistic catalog changes", async () => {
    const h = setup();
    h.bindings.blockCatalogRemovalForDrafts.mockReturnValue(true);
    await h.run();
    expect(h.bindings.blockCatalogRemovalForDrafts).toHaveBeenCalledWith([17]);
    expect(h.bindings.api[command as "rootsUnregister" | "projectsUnregister"]).not.toHaveBeenCalled();
    expect(h.bindings.setProjects).not.toHaveBeenCalled();
    expect(h.bindings.setRoots).not.toHaveBeenCalled();
  });

  it("rechecks drafts created during confirmation rather than trusting the prior render", async () => {
    const h = setup();
    h.bindings.requestListRemoval.mockImplementation(async () => {
      h.bindings.blockCatalogRemovalForDrafts.mockReturnValue(true);
      return { keepNotes: true, notesCount: 2 };
    });
    Object.assign(h.bindings, {
      unregisterRootConfirmationMessage: () => "Synthetic root confirmation",
      unregisterProjectConfirmationMessage: () => "Synthetic project confirmation"
    });
    await h.run(false);
    expect(h.bindings.api[command as "rootsUnregister" | "projectsUnregister"]).not.toHaveBeenCalled();
    expect(h.bindings.setProjects).not.toHaveBeenCalled();
  });

  it("leaves inventory and drafts alone when unregister confirmation is cancelled", async () => {
    const h = setup();
    h.bindings.requestListRemoval.mockResolvedValue(null);
    Object.assign(h.bindings, {
      unregisterRootConfirmationMessage: () => "Synthetic root confirmation",
      unregisterProjectConfirmationMessage: () => "Synthetic project confirmation"
    });
    await h.run(false);
    expect(h.bindings.api[command as "rootsUnregister" | "projectsUnregister"]).not.toHaveBeenCalled();
    expect(h.bindings.setProjects).not.toHaveBeenCalled();
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("cancelled. Nothing changed."));
  });

  it("checks again after yielding to the UI before the optimistic teardown", async () => {
    const h = setup();
    h.bindings.yieldToUi = async () => { h.bindings.blockCatalogRemovalForDrafts.mockReturnValue(true); };
    await h.run();
    expect(h.bindings.api[command as "rootsUnregister" | "projectsUnregister"]).not.toHaveBeenCalled();
    expect(h.bindings.setProjects).not.toHaveBeenCalled();
  });

  it("asks what happens to the notes, and sends exactly that choice to the list command", async () => {
    const h = setup();
    Object.assign(h.bindings, {
      unregisterRootConfirmationMessage: () => "Synthetic root confirmation",
      unregisterProjectConfirmationMessage: () => "Synthetic project confirmation"
    });
    h.bindings.requestListRemoval.mockResolvedValue({ keepNotes: false, notesCount: 3 });
    await h.run(false);
    // The dialog counts the notes of the project being removed.
    expect(h.bindings.requestListRemoval).toHaveBeenCalledWith(expect.stringContaining("Synthetic"), 17);
    expect(h.bindings.api[command as "rootsUnregister" | "projectsUnregister"]).toHaveBeenCalledWith(name === "unregisterRoot" ? 9 : 17, false);
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("Its notes and comments were deleted."));

    const kept = setup();
    Object.assign(kept.bindings, {
      unregisterRootConfirmationMessage: () => "Synthetic root confirmation",
      unregisterProjectConfirmationMessage: () => "Synthetic project confirmation"
    });
    await kept.run(false);
    expect(kept.bindings.api[command as "rootsUnregister" | "projectsUnregister"]).toHaveBeenCalledWith(name === "unregisterRoot" ? 9 : 17, true);
    expect(kept.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("They come back if you add this folder again."));
  });

  it("never erases notes by default when the choice came from the Remove dialog or was not given", async () => {
    const h = setup();
    await h.run(true);
    expect(h.bindings.requestListRemoval).not.toHaveBeenCalled();
    expect(h.bindings.api[command as "rootsUnregister" | "projectsUnregister"]).toHaveBeenCalledWith(name === "unregisterRoot" ? 9 : 17, true);

    const chosen = setup();
    await chosen.run(true, { keepNotes: false, notesCount: 1 });
    expect(chosen.bindings.requestListRemoval).not.toHaveBeenCalled();
    expect(chosen.bindings.api[command as "rootsUnregister" | "projectsUnregister"]).toHaveBeenCalledWith(name === "unregisterRoot" ? 9 : 17, false);
  });
});

describe("integrated catalog removal preserves drafts", () => {
  function setup() {
    const bindings = {
      removeProjectTarget: { id: 17, name: "Project A", path: "C:\\synthetic\\A" },
      roots: [],
      planJobId: null,
      pendingPostMoveUnregister: { current: {} as unknown },
      setPendingRemovalNotice: vi.fn(),
      setRemovalResult: vi.fn(),
      setReviewCheckRequest: vi.fn(),
      setRemoveProjectTarget: vi.fn(),
      blockCatalogRemovalForDrafts: vi.fn(() => true),
      projectRemovalExecution: (options: { fromApps: boolean; fromHangar: boolean; fromDisk: boolean }) => ({
        removeAppsNow: options.fromApps && !options.fromDisk,
        removeHangarNow: options.fromHangar && !options.fromDisk,
        reviewDisk: options.fromDisk,
        deferMetadata: options.fromApps || options.fromHangar
      }),
      removeProjectFromApps: vi.fn(async () => true),
      removeOrphanProject: vi.fn(),
      unregisterRoot: vi.fn(),
      selectProject: vi.fn(),
      showReview: vi.fn(),
      armDeleteAfterCheck: vi.fn(),
      disarmDeleteAfterCheck: vi.fn()
    };
    const run = (options: { fromApps: boolean; fromHangar: boolean; fromDisk: boolean }) => appCallback<(opts: typeof options) => Promise<void>>("confirmRemoveProject", "undoAppRemoval", bindings)(options);
    return { bindings, run };
  }

  it.each([false, true])("stops before selected app cleanup or disk review when catalog drafts exist (disk=%s)", async (fromDisk) => {
    const h = setup();
    await h.run({ fromApps: true, fromHangar: true, fromDisk });
    expect(h.bindings.blockCatalogRemovalForDrafts).toHaveBeenCalledWith([17]);
    expect(h.bindings.removeProjectFromApps).not.toHaveBeenCalled();
    expect(h.bindings.removeOrphanProject).not.toHaveBeenCalled();
    expect(h.bindings.showReview).not.toHaveBeenCalled();
    expect(h.bindings.pendingPostMoveUnregister.current).toBeNull();
  });

  it("hands the notes choice to the list removal, now or after the move", async () => {
    const notes = { keepNotes: false, notesCount: 4 };
    const now = setup();
    now.bindings.blockCatalogRemovalForDrafts.mockReturnValue(false);
    await now.run({ fromApps: false, fromHangar: true, fromDisk: false, notes } as never);
    expect(now.bindings.removeOrphanProject).toHaveBeenCalledWith(now.bindings.removeProjectTarget, { alreadyConfirmed: true, notes });

    const later = setup();
    later.bindings.blockCatalogRemovalForDrafts.mockReturnValue(false);
    Object.assign(later.bindings, {
      setPlanTargetNode: vi.fn(), setOperationPlan: vi.fn(), setRiskReport: vi.fn(), setPlanJobId: vi.fn(),
      setPlanJobStatus: vi.fn(), setPlanLoading: vi.fn(), setMutationBackupId: vi.fn(), setLastMutationMove: vi.fn(),
      setStatusText: vi.fn(), api: {}
    });
    await later.run({ fromApps: false, fromHangar: true, fromDisk: true, notes } as never);
    expect(later.bindings.removeOrphanProject).not.toHaveBeenCalled();
    expect(later.bindings.pendingPostMoveUnregister.current).toMatchObject({ fromHangar: true, notes });
  });

  it("does not block an unrelated AI-listing-only removal", async () => {
    const h = setup();
    await h.run({ fromApps: true, fromHangar: false, fromDisk: false });
    expect(h.bindings.blockCatalogRemovalForDrafts).not.toHaveBeenCalled();
    expect(h.bindings.removeProjectFromApps).toHaveBeenCalledOnce();
    expect(h.bindings.removeOrphanProject).not.toHaveBeenCalled();
  });

  it("hands \"Delete them…\" to the Delete dialog after the whole-project check, and keeps move as the default", async () => {
    const extra = {
      setPlanTargetNode: vi.fn(), setOperationPlan: vi.fn(), setRiskReport: vi.fn(), setPlanJobId: vi.fn(),
      setPlanJobStatus: vi.fn(), setPlanLoading: vi.fn(), setMutationBackupId: vi.fn(), setLastMutationMove: vi.fn(),
      setStatusText: vi.fn(), api: {}
    };
    const deleting = setup();
    deleting.bindings.blockCatalogRemovalForDrafts.mockReturnValue(false);
    Object.assign(deleting.bindings, extra);
    await deleting.run({ fromApps: true, fromHangar: true, fromDisk: true, filesAction: "delete" } as never);
    // Nothing leaves a list before the files are gone; the removal waits, marked as a delete.
    expect(deleting.bindings.removeProjectFromApps).not.toHaveBeenCalled();
    expect(deleting.bindings.removeOrphanProject).not.toHaveBeenCalled();
    expect(deleting.bindings.pendingPostMoveUnregister.current).toMatchObject({ fromApps: true, fromHangar: true, filesAction: "delete" });
    expect(deleting.bindings.armDeleteAfterCheck).toHaveBeenCalledExactlyOnceWith(17);
    expect(deleting.bindings.disarmDeleteAfterCheck).not.toHaveBeenCalled();
    expect(deleting.bindings.showReview).toHaveBeenCalledOnce();
    expect((extra.setStatusText.mock.calls.at(-1) as unknown[])[0]).toBe("Checking all of Project A. Next: choose how to delete its files. It stays in your AI apps and in Code Hangar until all its files are gone and its folder is empty.");

    const moving = setup();
    moving.bindings.blockCatalogRemovalForDrafts.mockReturnValue(false);
    Object.assign(moving.bindings, { ...extra, setStatusText: vi.fn() });
    await moving.run({ fromApps: false, fromHangar: true, fromDisk: true });
    expect(moving.bindings.pendingPostMoveUnregister.current).toMatchObject({ filesAction: "move" });
    expect(moving.bindings.armDeleteAfterCheck).not.toHaveBeenCalled();
    expect(moving.bindings.disarmDeleteAfterCheck).toHaveBeenCalledOnce();
  });

  it("stops reset before UI teardown, catalog deletion or app restart", async () => {
    const bindings = {
      blockCatalogRemovalForDrafts: vi.fn(() => true),
      beginProject: vi.fn(), loadProjectsLite: vi.fn(), planJobId: null, mutationBusy: false,
      setStatusText: vi.fn(), api: { resetAllProjects: vi.fn(), restartApp: vi.fn() }
    };
    await appCallback<() => Promise<void>>("resetAllProjects", "cancelScan", bindings)();
    expect(bindings.blockCatalogRemovalForDrafts).toHaveBeenCalledWith(null);
    expect(bindings.beginProject).not.toHaveBeenCalled();
    expect(bindings.api.resetAllProjects).not.toHaveBeenCalled();
    expect(bindings.api.restartApp).not.toHaveBeenCalled();
    const guard = app.slice(app.indexOf("const blockCatalogRemovalForDrafts"), app.indexOf("const mutationRestoreScopeRef"));
    expect(guard).toContain("getFileDraftSnapshot(), getValueDraftSnapshot()");
    expect(guard).toContain("setDraftsVisible(true)");
    expect(guard).not.toContain("dispatchFileDraft");
    expect(guard).not.toContain("discardValueDrafts");
  });
});

describe.each([
  ["runMutationRestore", "runMutationRestoreElsewhere", "mutationRestoreStart", "Restored ", "Restore cancelled. Nothing changed.", "Didn't restore "],
  ["runMutationRestoreElsewhere", "reviewFinalRemove", "mutationRestoreToFolderStart", "Restored to another folder: ", "Restore to another folder cancelled. Nothing changed.", "Didn't restore to "]
])("%s keeps restore results separate from view refresh", (name, nextName, command, restoredPrefix, cancelledMessage, conflictPrefix) => {
  function setup() {
    const result: {
      entryId: number;
      outcome: string;
      originalPath: string;
      restoredPath: string;
      reregisteredPath?: string | null;
      reregisteredRootId?: number | null;
    } = { entryId: 7, outcome: "restored", originalPath: "C:\\synthetic\\A\\README.md", restoredPath: "C:\\synthetic\\restored\\README.md" };
    const bindings = {
      mutationBusy: false,
      mutationRestoreScopeRef: { current: {} },
      setMutationBusy: vi.fn(), setMutationMessage: vi.fn(),
      requestConfirm: vi.fn(async () => true),
      refreshMutationActivity: vi.fn(async () => true),
      refreshSideData: vi.fn(async () => undefined),
      refreshCompletedMutationViews,
      displayLocalPath,
      setRestoreRowOutcomes: vi.fn(),
      // F11: a restore clears the finished move, so Review & clean stops saying the files are all in the recovery folder.
      setLastMutationMove: vi.fn(),
      // Starts the normal scan for a project the restore put back on the list.
      scanRestoredProject: vi.fn(async (_rootIds: number[]): Promise<"started" | "alreadyScanning" | { failed: string }> => "started"),
      restoredProjectScanNote,
      api: {
        pickFolder: vi.fn(async (): Promise<string | null> => "C:\\synthetic\\restored"),
        // Read-only check of the folder picked for Restore to another folder…
        mutationRestoreFolderCheck: vi.fn(async (..._args: unknown[]): Promise<void> => undefined),
        mutationTokenIssue: vi.fn(async () => ({ token: "synthetic-one-use" })),
        mutationRestoreStart: vi.fn(async () => result),
        mutationRestoreToFolderStart: vi.fn(async () => result)
      }
    };
    const mutation = bindings.api[command as "mutationRestoreStart" | "mutationRestoreToFolderStart"];
    const run = () => appCallback<(entryId: number) => Promise<void>>(name, nextName, bindings)(7);
    return { bindings, result, mutation, run };
  }

  it("retains a completed restore if sidebar refresh rejects and history returns false", async () => {
    const h = setup();
    h.bindings.refreshSideData.mockRejectedValue(new Error("sidebar unavailable"));
    h.bindings.refreshMutationActivity.mockResolvedValue(false);
    await h.run();
    expect(h.mutation).toHaveBeenCalledOnce();
    expect(h.bindings.refreshMutationActivity).toHaveBeenCalledWith({ silent: true });
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining(`${restoredPrefix}C:\\synthetic\\restored\\README.md.`));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("don't restore this file again"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("add the folder with Add projects"));
    expect(h.bindings.setMutationMessage.mock.calls.flat().join(" ")).not.toContain("Restore failed:");
    expect(h.bindings.setMutationMessage.mock.calls.flat().join(" ")).not.toContain("can't confirm how the restore");
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("keeps a recorded conflict distinct from a failed display refresh", async () => {
    const h = setup();
    h.mutation.mockResolvedValue({ ...h.result, outcome: "conflict" });
    h.bindings.refreshSideData.mockRejectedValue(new Error("sidebar unavailable"));
    await h.run();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining(conflictPrefix));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("a file is already there, and nothing was overwritten"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("The screen didn't fully refresh"));
    expect(h.bindings.setMutationMessage.mock.calls.flat().join(" ")).not.toContain("add the folder with Add projects");
    expect(h.bindings.setMutationMessage.mock.calls.flat().join(" ")).not.toContain(restoredPrefix + "C:");
    // Nothing came back, so Review & clean still says the files are in the recovery folder.
    expect(h.bindings.setLastMutationMove).not.toHaveBeenCalled();
  });

  it("clears the finished move once the file is back, so Review & clean stops saying it's in the recovery folder", async () => {
    const h = setup();
    await h.run();
    expect(h.bindings.setLastMutationMove).toHaveBeenCalledWith(null);
  });

  it("says it waits for the Windows answer, then recounts Delete permanently once the busy state is let go", async () => {
    const h = setup();
    const order: string[] = [];
    const bindings = h.bindings as Record<string, unknown>;
    bindings.awaitWindowsAnswer = vi.fn((waiting: string) => { order.push(`wait:${waiting}`); });
    bindings.windowsCallReturned = vi.fn(() => { order.push("returned"); });
    bindings.afterRestoreSent = vi.fn(() => { order.push("after"); });
    h.bindings.setMutationBusy.mockImplementation((busy: boolean) => { order.push(`busy:${busy}`); });
    h.mutation.mockImplementation(async () => { order.push("restore"); return h.result; });
    await h.run();
    expect(order).toEqual([
      "busy:true",
      "wait:Waiting for your answer in Windows. Nothing is restored until you answer the Windows question.",
      "restore",
      "returned",
      "busy:false",
      "after"
    ]);
  });

  it("recounts nothing when the restore was never sent", async () => {
    const h = setup();
    const afterRestoreSent = vi.fn();
    (h.bindings as Record<string, unknown>).afterRestoreSent = afterRestoreSent;
    h.bindings.requestConfirm.mockResolvedValue(false);
    await h.run();
    expect(afterRestoreSent).not.toHaveBeenCalled();
  });

  it("submits nothing when confirmation is cancelled", async () => {
    const h = setup();
    h.bindings.requestConfirm.mockResolvedValue(false);
    await h.run();
    expect(h.mutation).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(cancelledMessage);
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("distinguishes token failure before dispatch from uncertain mutation response", async () => {
    const h = setup();
    h.bindings.api.mutationTokenIssue.mockRejectedValue(new Error("unlock unavailable"));
    await h.run();
    expect(h.mutation).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("didn't start: unlock unavailable. Nothing changed."));
    h.bindings.api.mutationTokenIssue.mockResolvedValue({ token: "synthetic-one-use" });
    h.mutation.mockRejectedValue(new Error("restore response unavailable"));
    await h.run();
    expect(h.mutation).toHaveBeenCalledOnce();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("The file may already have moved"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("can't confirm how the restore"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.not.stringContaining("Nothing changed"));
    expect(h.bindings.refreshMutationActivity).toHaveBeenCalledOnce();
  });

  it("aborts if committed navigation changed while confirmation was pending", async () => {
    const h = setup();
    h.bindings.requestConfirm.mockImplementation(async () => {
      h.bindings.mutationRestoreScopeRef.current = {};
      return true;
    });
    await h.run();
    expect(h.mutation).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).not.toHaveBeenCalled();
  });

  it("refreshes the journal but does not overwrite another context after a late restore result", async () => {
    const h = setup();
    h.mutation.mockImplementation(async () => {
      h.bindings.mutationRestoreScopeRef.current = {};
      return h.result;
    });
    await h.run();
    expect(h.bindings.refreshMutationActivity).toHaveBeenCalledOnce();
    expect(h.bindings.setMutationMessage).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("does not publish an old refresh warning after navigation changed the committed context", async () => {
    const h = setup();
    h.bindings.refreshSideData.mockImplementation(async () => {
      h.bindings.mutationRestoreScopeRef.current = {};
      throw new Error("late sidebar failure");
    });
    await h.run();
    expect(h.bindings.setMutationMessage).toHaveBeenCalledExactlyOnceWith(`${restoredPrefix}${h.result.restoredPath}. If its project isn't in your list any more, add the folder with Add projects.`);
    const scope = app.slice(app.indexOf("const mutationRestoreScopeRef"), app.indexOf('if (primaryView !== "review")'));
    expect(scope).toContain("useLayoutEffect");
    expect(scope).toContain("mutationRestoreScopeRef.current = {}");
    expect(scope).toContain("[primaryView, rightPaneView, selectedProjectId]");
    expect(scope).toContain("return () => { mutationRestoreScopeRef.current = {}; }");
  });

  it("reports automatic listing when restore re-registers the project folder", async () => {
    const h = setup();
    h.mutation.mockResolvedValue({ ...h.result, reregisteredPath: "C:\\synthetic\\restored" });
    await h.run();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("C:\\synthetic\\restored is back in your projects"));
    expect(h.bindings.setMutationMessage.mock.calls.flat().join(" ")).not.toContain("add the folder with Add projects");
  });

  it("does not dispatch while another mutation is busy", async () => {
    const h = setup();
    h.bindings.mutationBusy = true;
    await h.run();
    expect(h.mutation).not.toHaveBeenCalled();
    expect(h.bindings.requestConfirm).not.toHaveBeenCalled();
  });

  // Native QA of build "b" 2026-09-24: a project restored to its folder came back
  // as "Not scanned yet" until a manual Re-scan.
  it("starts the normal scan for a project the restore put back on the list", async () => {
    const h = setup();
    h.mutation.mockResolvedValue({ ...h.result, reregisteredPath: "C:\\synthetic\\restored", reregisteredRootId: 41 });
    await h.run();
    expect(h.bindings.scanRestoredProject).toHaveBeenCalledExactlyOnceWith([41]);
    const message = h.bindings.setMutationMessage.mock.calls.at(-1)?.[0] as string;
    expect(message).toContain("C:\\synthetic\\restored is back in your projects. Code Hangar is scanning it now. Scanning only reads your files.");
    // The scan starts after the restore finished, never before it.
    expect(h.mutation.mock.invocationCallOrder[0]).toBeLessThan(h.bindings.scanRestoredProject.mock.invocationCallOrder[0]);
  });

  it("says so when a scan already covers the re-added project, and keeps the restore when a scan can't start", async () => {
    const h = setup();
    h.mutation.mockResolvedValue({ ...h.result, reregisteredPath: "C:\\synthetic\\restored", reregisteredRootId: 41 });
    h.bindings.scanRestoredProject.mockResolvedValueOnce("alreadyScanning");
    await h.run();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("is back in your projects. It's already being scanned."));
    h.bindings.scanRestoredProject.mockResolvedValueOnce({ failed: "another scan is starting" });
    await h.run();
    const message = h.bindings.setMutationMessage.mock.calls.at(-1)?.[0] as string;
    expect(message).toContain(`${restoredPrefix}C:\\synthetic\\restored\\README.md.`);
    expect(message).toContain("Couldn't start its scan yet: another scan is starting. Use Re-scan on the project.");
    expect(message).not.toContain("can't confirm how the restore");
  });

  it("starts no scan when nothing was put back on the list", async () => {
    const h = setup();
    await h.run();
    h.mutation.mockResolvedValue({ ...h.result, outcome: "conflict", reregisteredRootId: 41 });
    await h.run();
    h.mutation.mockRejectedValue(new Error("restore response unavailable"));
    await h.run();
    expect(h.bindings.scanRestoredProject).not.toHaveBeenCalled();
  });

  it("shows result paths without the Windows long-path prefix", async () => {
    const h = setup();
    h.mutation.mockResolvedValue({ ...h.result, restoredPath: "\\\\?\\C:\\synthetic\\restored\\README.md", reregisteredPath: "\\\\?\\C:\\synthetic\\restored" });
    await h.run();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining(`${restoredPrefix}C:\\synthetic\\restored\\README.md.`));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("C:\\synthetic\\restored is back in your projects"));
    expect(h.bindings.setMutationMessage.mock.calls.flat().join(" ")).not.toContain("\\\\?\\");
  });

  if (name === "runMutationRestore") {
    it("remembers a conflict on the file's row until a later restore of it ends differently", async () => {
      const h = setup();
      const rows = () => {
        const updater = h.bindings.setRestoreRowOutcomes.mock.calls.at(-1)?.[0] as (current: ReadonlyMap<number, string>) => ReadonlyMap<number, string>;
        return Array.from(updater(new Map([[7, "conflict"], [8, "unknown"]])).entries());
      };
      h.mutation.mockResolvedValue({ ...h.result, outcome: "conflict" });
      await h.run();
      expect(h.bindings.setRestoreRowOutcomes).toHaveBeenCalledOnce();
      expect(rows()).toEqual([[7, "conflict"], [8, "unknown"]]);
      expect(Array.from((h.bindings.setRestoreRowOutcomes.mock.calls[0]?.[0] as (current: ReadonlyMap<number, string>) => ReadonlyMap<number, string>)(new Map()).entries())).toEqual([[7, "conflict"]]);
      h.mutation.mockResolvedValue(h.result);
      await h.run();
      expect(rows()).toEqual([[8, "unknown"]]);
      h.mutation.mockRejectedValue(new Error("restore response unavailable"));
      await h.run();
      expect(rows()).toEqual([[7, "unknown"], [8, "unknown"]]);
    });

    it("marks no row when nothing was sent", async () => {
      const h = setup();
      h.bindings.api.mutationTokenIssue.mockRejectedValue(new Error("unlock unavailable"));
      await h.run();
      h.bindings.requestConfirm.mockResolvedValue(false);
      await h.run();
      expect(h.bindings.setRestoreRowOutcomes).not.toHaveBeenCalled();
    });
  }

  if (name === "runMutationRestoreElsewhere") {
    it("marks no row: a conflict there is about the folder you chose, not the file's own place", async () => {
      const h = setup();
      h.mutation.mockResolvedValue({ ...h.result, outcome: "conflict" });
      await h.run();
      expect(h.bindings.setRestoreRowOutcomes).not.toHaveBeenCalled();
    });

    // Native QA of build "b" 2026-09-24: a folder on another drive failed inside the
    // restore. It is now refused at pick time, before the confirmation or a permission.
    it("refuses a folder on another drive at pick time, in plain words, before anything starts", async () => {
      const h = setup();
      h.bindings.api.mutationRestoreFolderCheck.mockRejectedValue(new Error(
        "The folder D:\\Restore is on a different drive from the recovery folder that holds this file. Code Hangar restores files only within one drive for now. A restore to another drive would make a new copy without some Windows details, such as permissions. Nothing was restored. Choose a folder on the same drive as the recovery folder."
      ));
      await h.run();
      expect(h.bindings.api.mutationRestoreFolderCheck).toHaveBeenCalledExactlyOnceWith(7, "C:\\synthetic\\restored");
      expect(h.bindings.requestConfirm).not.toHaveBeenCalled();
      expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
      expect(h.mutation).not.toHaveBeenCalled();
      expect(h.bindings.refreshMutationActivity).not.toHaveBeenCalled();
      const message = h.bindings.setMutationMessage.mock.calls.at(-1)?.[0] as string;
      expect(message).toBe("Couldn't restore to that folder: the folder is on a different drive from the recovery folder. Code Hangar restores files only within one drive for now. A restore to another drive would make a new copy without some Windows details, such as permissions. Nothing was restored. The file is still in the recovery folder. Choose a folder on the same drive as the recovery folder.");
      expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
    });

    it("checks the picked folder before the confirmation", async () => {
      const h = setup();
      await h.run();
      expect(h.bindings.api.mutationRestoreFolderCheck).toHaveBeenCalledExactlyOnceWith(7, "C:\\synthetic\\restored");
      expect(h.bindings.api.mutationRestoreFolderCheck.mock.invocationCallOrder[0]).toBeLessThan(h.bindings.requestConfirm.mock.invocationCallOrder[0]);
      expect(h.mutation).toHaveBeenCalledOnce();
    });

    it("contains folder-picker errors and cancellation without dispatch or stuck busy state", async () => {
      const h = setup();
      h.bindings.api.pickFolder.mockRejectedValue(new Error("picker unavailable"));
      await expect(h.run()).resolves.toBeUndefined();
      expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("didn't start: picker unavailable. Nothing changed."));
      const messagesBeforeCancel = h.bindings.setMutationMessage.mock.calls.length;
      h.bindings.api.pickFolder.mockResolvedValue(null);
      await h.run();
      expect(h.mutation).not.toHaveBeenCalled();
      expect(h.bindings.requestConfirm).not.toHaveBeenCalled();
      // Cancelling the folder picker is the person's choice: it reports nothing.
      expect(h.bindings.setMutationMessage).toHaveBeenCalledTimes(messagesBeforeCancel);
      expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
    });
  }
});

describe("Restore all sends each file through the ordinary non-overwriting restore", () => {
  function setup() {
    let tokenCount = 0;
    const bindings = {
      mutationBusy: false,
      mutationRestoreScopeRef: { current: {} },
      restoreAllStopRef: { current: false },
      setMutationBusy: vi.fn(), setMutationMessage: vi.fn(), setStatusText: vi.fn(),
      setRestoreAllProgress: vi.fn(), setRestoreAllResult: vi.fn(),
      setProjects: vi.fn(), setProjectsFromCache: vi.fn(),
      requestConfirm: vi.fn(async () => true),
      refreshMutationActivity: vi.fn(async () => true),
      refreshSideData: vi.fn(async () => undefined),
      refreshCompletedMutationViews,
      displayLocalPath,
      setRestoreRowOutcomes: vi.fn(),
      setLastMutationMove: vi.fn(),
      scanRestoredProject: vi.fn(async (_rootIds: number[]): Promise<"started" | "alreadyScanning" | { failed: string }> => "started"),
      restoredProjectScanNote,
      api: {
        // Read-only: the group's files on every Recovery page (newest first).
        mutationRestorableEntries: vi.fn(async (_scope: unknown): Promise<{ entries: Array<{ id: number; operationId?: number | null; originalPath: string; storedPath: string; spaceRecovered: number; status: string }>; total: number; truncated: boolean }> => ({
          entries: [1, 2, 3].map((id) => ({ id, operationId: 4, originalPath: `C:\\synthetic\\A\\${id}.md`, storedPath: `D:\\held\\${id}.md`, spaceRecovered: 0, status: "quarantined" })),
          total: 3,
          truncated: false
        })),
        mutationTokenIssue: vi.fn(async () => ({ token: `one-use-${++tokenCount}` })),
        // One Windows question for the exact list; its approval covers each file once.
        mutationRestoreBatchApprove: vi.fn(async (_entryIds: number[]) => "restore-batch-1"),
        mutationRestoreStart: vi.fn(async (entryId: number): Promise<{ entryId: number; outcome: string; originalPath: string; restoredPath?: string | null; conflictPath?: string | null; reregisteredPath?: string | null; reregisteredRootId?: number | null }> => ({
          entryId, outcome: "restored", originalPath: `C:\\synthetic\\A\\${entryId}.md`, restoredPath: `C:\\synthetic\\A\\${entryId}.md`
        })),
        projectsList: vi.fn(async () => [])
      }
    };
    const group = {
      label: "Project A",
      shownOnPage: 3,
      scope: { kind: "folder", root: "C:\\synthetic\\A", excludeRoots: [] as string[] },
      belongs: vi.fn((entry: { originalPath: string }) => !entry.originalPath.startsWith("C:\\synthetic\\A\\nested\\"))
    };
    const run = () => appCallback<(value: typeof group) => Promise<void>>("runMutationRestoreAll", "stopRestoreAll", bindings)(group);
    const result = () => bindings.setRestoreAllResult.mock.calls.at(-1)?.[0] as { summary: string; items: Array<{ entryId: number; outcome: string }> };
    const listFiles = (ids: number[], truncated = false) => bindings.api.mutationRestorableEntries.mockResolvedValue({
      entries: ids.map((id) => ({ id, operationId: 4, originalPath: `C:\\synthetic\\A\\${id}.md`, storedPath: `D:\\held\\${id}.md`, spaceRecovered: 0, status: "quarantined" })),
      total: ids.length,
      truncated
    });
    // The row updater Restore all passed, applied to what the rows showed before.
    const rowOutcomes = (before: Array<[number, string]> = []) => {
      const updater = bindings.setRestoreRowOutcomes.mock.calls.at(-1)?.[0] as (current: ReadonlyMap<number, string>) => ReadonlyMap<number, string>;
      return Array.from(updater(new Map(before)).entries());
    };
    return { bindings, group, run, result, listFiles, rowOutcomes };
  }

  it("scans a project it put back on the list once, after every file is back", async () => {
    const h = setup();
    h.bindings.api.mutationRestoreStart.mockImplementation(async (entryId: number) => ({
      entryId, outcome: "restored", originalPath: `C:\\synthetic\\A\\${entryId}.md`, restoredPath: `C:\\synthetic\\A\\${entryId}.md`,
      // Only the first restore re-adds the folder; later ones find it listed.
      ...(entryId === 1 ? { reregisteredPath: "C:\\synthetic\\A", reregisteredRootId: 12 } : {})
    }));
    await h.run();
    expect(h.bindings.setLastMutationMove).toHaveBeenCalledWith(null);
    expect(h.bindings.api.mutationRestoreStart).toHaveBeenCalledTimes(3);
    expect(h.bindings.scanRestoredProject).toHaveBeenCalledExactlyOnceWith([12]);
    const lastRestore = Math.max(...h.bindings.api.mutationRestoreStart.mock.invocationCallOrder);
    expect(h.bindings.scanRestoredProject.mock.invocationCallOrder[0]).toBeGreaterThan(lastRestore);
    expect(h.result().summary).toBe("Restored all 3 files from Project A.");
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("C:\\synthetic\\A is back in your projects. Code Hangar is scanning it now."));
  });

  it("waits for the one Windows answer, then recounts Delete permanently after the files went back", async () => {
    const h = setup();
    const order: string[] = [];
    const bindings = h.bindings as Record<string, unknown>;
    bindings.awaitWindowsAnswer = vi.fn(() => { order.push("wait"); });
    bindings.windowsCallReturned = vi.fn(() => { order.push("returned"); });
    bindings.afterRestoreSent = vi.fn(() => { order.push("after"); });
    h.bindings.api.mutationRestoreBatchApprove.mockImplementation(async () => { order.push("approve"); return "restore-batch-1"; });
    h.bindings.setMutationBusy.mockImplementation((busy: boolean) => { order.push(`busy:${busy}`); });
    await h.run();
    expect(order).toEqual(["busy:true", "wait", "approve", "returned", "busy:false", "after"]);
  });

  it("recounts nothing when Restore all was cancelled before any file was sent", async () => {
    const h = setup();
    const afterRestoreSent = vi.fn();
    (h.bindings as Record<string, unknown>).afterRestoreSent = afterRestoreSent;
    h.bindings.requestConfirm.mockResolvedValue(false);
    await h.run();
    expect(afterRestoreSent).not.toHaveBeenCalled();
  });

  it("starts no scan when no project was put back on the list", async () => {
    const h = setup();
    await h.run();
    expect(h.bindings.scanRestoredProject).not.toHaveBeenCalled();
  });

  it("lists the whole project, not only this page, and states the real total before anything starts", async () => {
    const h = setup();
    h.group.shownOnPage = 2;
    h.listFiles([9, 8, 7, 6, 5]);
    await h.run();
    expect(h.bindings.api.mutationRestorableEntries).toHaveBeenCalledExactlyOnceWith(h.group.scope);
    expect(h.bindings.requestConfirm).toHaveBeenCalledOnce();
    const [question, options] = h.bindings.requestConfirm.mock.calls[0] as unknown as [string, { confirmLabel: string }];
    expect(question).toContain("Restore all 5 files from Project A?");
    expect(question).toContain("including 3 on other pages of Recovery");
    expect(question).toContain("overwrites nothing");
    expect(options.confirmLabel).toBe("Restore 5 files");
    // The list is read before the question: no permission and no restore before the answer.
    expect(h.bindings.api.mutationRestorableEntries.mock.invocationCallOrder[0]).toBeLessThan(h.bindings.requestConfirm.mock.invocationCallOrder[0]!);
    expect(h.bindings.api.mutationRestoreBatchApprove.mock.invocationCallOrder[0]).toBeGreaterThan(h.bindings.requestConfirm.mock.invocationCallOrder[0]!);
    // One Windows question names every file, including those on other pages.
    expect(h.bindings.api.mutationRestoreBatchApprove).toHaveBeenCalledExactlyOnceWith([9, 8, 7, 6, 5]);
    expect(h.bindings.api.mutationRestoreStart.mock.calls).toEqual([[9, "restore-batch-1"], [8, "restore-batch-1"], [7, "restore-batch-1"], [6, "restore-batch-1"], [5, "restore-batch-1"]]);
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Restored all 5 files from Project A."));
  });

  it("keeps a nested project's files out of the group, as the Recovery page does", async () => {
    const h = setup();
    h.bindings.api.mutationRestorableEntries.mockResolvedValue({
      entries: [
        { id: 3, operationId: 4, originalPath: "C:\\synthetic\\A\\nested\\x.md", storedPath: "D:\\held\\x.md", spaceRecovered: 0, status: "quarantined" },
        { id: 2, operationId: 4, originalPath: "C:\\synthetic\\A\\2.md", storedPath: "D:\\held\\2.md", spaceRecovered: 0, status: "quarantined" },
        { id: 1, operationId: 4, originalPath: "C:\\synthetic\\A\\1.md", storedPath: "D:\\held\\1.md", spaceRecovered: 0, status: "quarantined" }
      ],
      total: 3,
      truncated: false
    });
    await h.run();
    expect((h.bindings.requestConfirm.mock.calls[0] as unknown as [string])[0]).toContain("Restore all 2 files from Project A?");
    expect(h.bindings.api.mutationRestoreStart.mock.calls.map(([entryId]) => entryId)).toEqual([2, 1]);
  });

  it("changes nothing when the list can't be read, or no file is left", async () => {
    const h = setup();
    h.bindings.api.mutationRestorableEntries.mockRejectedValueOnce(new Error("database busy"));
    await h.run();
    expect(h.bindings.requestConfirm).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationRestoreBatchApprove).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationRestoreStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("database busy. Nothing changed."));
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
    h.listFiles([]);
    await h.run();
    expect(h.bindings.requestConfirm).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationRestoreStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("No files from Project A are in the recovery folder any more."));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Nothing changed."));
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("says so when the list is cut short, and asks nothing if you leave while it loads", async () => {
    const h = setup();
    h.listFiles([2, 1], true);
    await h.run();
    expect((h.bindings.requestConfirm.mock.calls[0] as unknown as [string])[0]).toContain("run Restore all again afterwards for the rest");
    const left = setup();
    left.bindings.api.mutationRestorableEntries.mockImplementation(async () => {
      left.bindings.mutationRestoreScopeRef.current = {};
      return { entries: [], total: 0, truncated: false };
    });
    await left.run();
    expect(left.bindings.requestConfirm).not.toHaveBeenCalled();
    expect(left.bindings.setMutationMessage).not.toHaveBeenCalled();
    expect(left.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("keeps each file's latest result on its row after the result card closes", async () => {
    const h = setup();
    h.bindings.api.mutationRestoreStart.mockImplementation(async (entryId: number) => {
      if (entryId === 2) return { entryId, outcome: "conflict", originalPath: "C:\\synthetic\\A\\2.md", conflictPath: "C:\\synthetic\\A\\2.md" };
      if (entryId === 3) throw new Error("restore response unavailable");
      return { entryId, outcome: "restored", originalPath: `C:\\synthetic\\A\\${entryId}.md`, restoredPath: `C:\\synthetic\\A\\${entryId}.md` };
    });
    h.listFiles([1, 2, 3, 4]);
    await h.run();
    // 1 went back (its old mark goes), 2 hit a file in its place, 3 is unclear, 4 was never
    // started and keeps the earlier conflict it had.
    expect(h.rowOutcomes([[1, "conflict"], [4, "conflict"]])).toEqual([[4, "conflict"], [2, "conflict"], [3, "unknown"]]);
    expect(h.rowOutcomes()).toEqual([[2, "conflict"], [3, "unknown"], [4, "notTried"]]);
  });

  it("asks once in Code Hangar and once in Windows for the whole list, and skips a conflict without overwriting", async () => {
    const h = setup();
    h.bindings.api.mutationRestoreStart.mockImplementation(async (entryId: number) => entryId === 2
      ? { entryId, outcome: "conflict", originalPath: "C:\\synthetic\\A\\2.md", conflictPath: "C:\\synthetic\\A\\2.md" }
      : { entryId, outcome: "restored", originalPath: `C:\\synthetic\\A\\${entryId}.md`, restoredPath: `C:\\synthetic\\A\\${entryId}.md`, reregisteredPath: entryId === 1 ? "C:\\synthetic\\A" : null });
    await h.run();
    expect(h.bindings.requestConfirm).toHaveBeenCalledOnce();
    expect(h.bindings.api.mutationRestoreBatchApprove).toHaveBeenCalledExactlyOnceWith([1, 2, 3]);
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationRestoreStart.mock.calls).toEqual([[1, "restore-batch-1"], [2, "restore-batch-1"], [3, "restore-batch-1"]]);
    expect(h.result().items.map((item) => item.outcome)).toEqual(["restored", "conflict", "restored"]);
    expect(h.result().summary).toBe("Restored 2 of 3 files from Project A.");
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Restored 2 of 3 files from Project A."));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("C:\\synthetic\\A is back in your projects."));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("1 wasn't restored because a file was already in its place; nothing was overwritten."));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Files that weren't restored were left in the recovery folder."));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.not.stringContaining("Restored all"));
    expect(h.bindings.refreshMutationActivity).toHaveBeenCalledOnce();
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("stops at an unclear answer instead of carrying on, and says which files were never started", async () => {
    const h = setup();
    h.bindings.api.mutationRestoreStart.mockImplementation(async (entryId: number) => {
      if (entryId === 2) throw new Error("restore response unavailable");
      return { entryId, outcome: "restored", originalPath: `C:\\synthetic\\A\\${entryId}.md`, restoredPath: `C:\\synthetic\\A\\${entryId}.md` };
    });
    await h.run();
    expect(h.bindings.api.mutationRestoreStart).toHaveBeenCalledTimes(2);
    expect(h.result().items.map((item) => item.outcome)).toEqual(["restored", "unknown", "notTried"]);
    expect(h.result().summary).toContain("Code Hangar stopped there, so 1 file wasn't started.");
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Code Hangar can't confirm what happened to C:\\synthetic\\A\\2.md"));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Code Hangar stopped there, so 1 file wasn't started."));
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("The other files that weren't restored were left in the recovery folder."));
  });

  it("restores nothing when the Windows question is answered No", async () => {
    const h = setup();
    h.bindings.api.mutationRestoreBatchApprove.mockRejectedValueOnce(new Error("Cancelled in Windows. Nothing was restored."));
    await h.run();
    expect(h.bindings.api.mutationRestoreStart).not.toHaveBeenCalled();
    expect(h.bindings.setRestoreAllResult).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("Nothing was restored."));
    expect(h.bindings.refreshMutationActivity).not.toHaveBeenCalled();
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });

  it("finishes the current file after Stop and starts no more", async () => {
    const h = setup();
    h.bindings.api.mutationRestoreStart.mockImplementationOnce(async (entryId: number) => {
      h.bindings.restoreAllStopRef.current = true;
      return { entryId, outcome: "restored", originalPath: "C:\\synthetic\\A\\1.md", restoredPath: "C:\\synthetic\\A\\1.md" };
    });
    await h.run();
    expect(h.bindings.api.mutationRestoreStart).toHaveBeenCalledOnce();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("You stopped it, so 2 files weren't started."));
    expect(h.bindings.restoreAllStopRef.current).toBe(false);
  });

  it("names files in the result without the Windows long-path prefix", async () => {
    const h = setup();
    h.bindings.api.mutationRestoreStart.mockImplementation(async (entryId: number) => entryId === 2
      ? { entryId, outcome: "conflict", originalPath: "\\\\?\\C:\\synthetic\\A\\2.md", conflictPath: "\\\\?\\C:\\synthetic\\B\\2.md" }
      : { entryId, outcome: "restored", originalPath: `C:\\synthetic\\A\\${entryId}.md`, restoredPath: `\\\\?\\C:\\synthetic\\A\\${entryId}.md`, reregisteredPath: entryId === 1 ? "\\\\?\\C:\\synthetic\\A" : null });
    await h.run();
    const items = h.result().items as Array<{ entryId: number; outcome: string; path: string; detail?: string | null }>;
    expect(items.map((item) => item.path)).toEqual(["C:\\synthetic\\A\\1.md", "C:\\synthetic\\A\\2.md", "C:\\synthetic\\A\\3.md"]);
    expect(items[1]?.detail).toBe("A file was already at C:\\synthetic\\B\\2.md.");
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith(expect.stringContaining("C:\\synthetic\\A is back in your projects."));
    expect(JSON.stringify(h.bindings.setRestoreAllResult.mock.calls) + h.bindings.setMutationMessage.mock.calls.flat().join(" ")).not.toContain("?\\");
  });

  it("restores nothing when the single confirmation is cancelled", async () => {
    const h = setup();
    h.bindings.requestConfirm.mockResolvedValue(false);
    await h.run();
    expect(h.bindings.api.mutationTokenIssue).not.toHaveBeenCalled();
    expect(h.bindings.api.mutationRestoreStart).not.toHaveBeenCalled();
    expect(h.bindings.setMutationMessage).toHaveBeenLastCalledWith("Restore cancelled. Nothing changed.");
    expect(h.bindings.setMutationBusy).toHaveBeenLastCalledWith(false);
  });
});

describe("an unconfirmed permanent-delete record never holds off closing", () => {
  it("names only a delete the record says is running; interrupted, unknown and unreadable records keep Delete off without blocking close", () => {
    const refresh = app.slice(app.indexOf("const refreshFinalRemovePreview = useCallback"), app.indexOf("const refreshMutationActivity = useCallback"));
    const named = refresh.split("setRunningMutation(");
    expect(named).toHaveLength(2);
    expect(named[0].trimEnd().endsWith('if (recoveryState === "active") {')).toBe(true);
    // Both journal-blocked paths still keep the buttons off.
    expect(refresh.split("setMutationBusy(true);")).toHaveLength(3);
    // The close guard reads named activities, never the bare busy flag.
    const guard = app.slice(app.indexOf("const nativeClose = useNativeCloseGuard({"), app.indexOf("const blockCatalogRemovalForDrafts"));
    expect(guard).toContain("activities: runningMutation ? [runningMutation] : [],");
    expect(guard).not.toContain("|| mutationBusy");
    expect(guard).not.toContain("editSaving ||");
    expect(guard).not.toMatch(/\bsaving:/);
  });
});
