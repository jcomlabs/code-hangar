// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import { refreshCompletedMutationViews } from "../mutationFeedback";
import { supportedRemovalAppNames } from "../removeProjectDialog";
import * as backendMessage from "../backendMessage";

const app = ts.createSourceFile("App.tsx", readFileSync(new URL("../App.tsx", import.meta.url), "utf8"), ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);

// Select just the real callback declaration: restoreAppRemoval is followed by
// effects, which must never be executed by this bounded, no-IPC unit harness.
function appCallback<T>(name: string, bindings: Record<string, unknown>): T {
  const component = app.statements.find((statement): statement is ts.FunctionDeclaration => ts.isFunctionDeclaration(statement) && statement.name?.text === "App");
  const declaration = component?.body?.statements.filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .find((candidate) => ts.isIdentifier(candidate.name) && candidate.name.text === name);
  if (!declaration) throw new Error(`Missing App callback ${name}`);
  const { outputText } = ts.transpileModule(`const ${declaration.getText(app)};`, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
  });
  // App callbacks put backend errors into plain words with the real presenter.
  const scope: Record<string, unknown> = { ...backendMessage, ...bindings };
  return new Function(...Object.keys(scope), "useCallback", `${outputText}\nreturn ${name};`)(
    ...Object.values(scope), (callback: unknown) => callback
  ) as T;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

const removal = (id: string) => ({ id, projectName: `Project ${id}`, removedAtUnix: 1, records: [{ app: "Cursor" }] });
type Removal = ReturnType<typeof removal>;
type Undo = { name: string; id: string } | null;
type Update<T> = T | ((current: T) => T);

function harness() {
  let undo: Undo = { id: "A", name: "Project A" };
  let removals: Removal[] = [removal("A"), removal("B")];
  const bindings = {
    appRemovalStateRef: { current: { request: 0, list: 0 } },
    recoveryHistoryRequestRef: { current: 0 },
    recoveryHistoryCursorsRef: { current: [null] as Array<number | null> },
    setRecoveryHistoryPage: vi.fn(),
    setRecoveryHistoryLoading: vi.fn(),
    setRecoveryHistoryError: vi.fn(),
    mutationRestoreScopeRef: { current: {} },
    setStatusText: vi.fn(),
    setMutationMessage: vi.fn(),
    setMutationActivity: vi.fn(),
    setAppRemovalUndo: vi.fn((next: Update<Undo>) => { undo = typeof next === "function" ? next(undo) : next; }),
    setAppRemovals: vi.fn((next: Update<Removal[]>) => { removals = typeof next === "function" ? next(removals) : next; }),
    refreshCompletedMutationViews,
    supportedRemovalAppNames,
    api: {
      appRemovalRestore: vi.fn(async (_id: string) => undefined),
      appRemovalsList: vi.fn(async (): Promise<Removal[]> => [...removals]),
      removeProjectFromApps: vi.fn(async (projectId: number) => removal(projectId === 2 ? "B" : "A")),
      mutationActivityLog: vi.fn(async () => ({ operations: [], backups: [], storedEntries: [] }))
    }
  };
  const restore = appCallback<(id: string, name: string) => Promise<void>>("restoreAppRemoval", bindings);
  const remove = appCallback<(project: { id: number; name: string }, armUndo?: boolean) => Promise<boolean>>("removeProjectFromApps", bindings);
  const refresh = appCallback<(options?: { silent?: boolean; cursors?: Array<number | null> }) => Promise<boolean>>("refreshMutationActivity", bindings);
  const runUndo = () => appCallback<() => Promise<void>>("undoAppRemoval", { ...bindings, appRemovalUndo: undo, restoreAppRemoval: restore })();
  return { bindings, restore, remove, refresh, runUndo, get undo() { return undo; }, get removals() { return removals; } };
}

describe("stored-file page request lifecycle", () => {
  it.each([
    [false, "ready", true, "ready", false],
    [true, "journalIdlePreviewUnavailable", true, "ready", false],
    [true, "journalBlocked", true, "ready", false],
    [true, "journalBlocked", false, "ready", true],
    [true, "journalBlocked", false, "checking", false],
    [true, "ready", true, "ready", true]
  ] as const)("reports a complete refresh only for the applicable successful reads (%s, %s, %s, %s)", async (history, cleanup, available, check, expected) => {
    const refresh = appCallback<() => Promise<boolean>>("refreshRecoveryData", {
      refreshMutationActivity: async () => history, refreshFinalRemovePreview: async () => cleanup,
      mutationAvailable: available, mutationCapabilityCheck: check
    });
    expect(await refresh()).toBe(expected);
  });

  it("keeps the last confirmed page on error and clears the inventory error when a retry succeeds", async () => {
    const h = harness();
    expect(await h.refresh()).toBe(true);
    h.bindings.api.mutationActivityLog.mockRejectedValueOnce(new Error("fixture read failed"));
    expect(await h.refresh({ cursors: [null, 164] })).toBe(false);
    expect(h.bindings.recoveryHistoryCursorsRef.current).toEqual([null]);
    expect(h.bindings.setRecoveryHistoryError).toHaveBeenLastCalledWith({ cause: expect.any(Error) });
    expect(h.bindings.setMutationActivity).toHaveBeenCalledTimes(1);
    expect(await h.refresh()).toBe(true);
    expect(h.bindings.setRecoveryHistoryError).toHaveBeenLastCalledWith(null);
    expect(h.bindings.setMutationMessage).not.toHaveBeenCalled();
  });

  it("commits page navigation only on success and refreshes the same cursor afterward", async () => {
    const h = harness();
    expect(await h.refresh({ cursors: [null, 164] })).toBe(true);
    expect(h.bindings.api.mutationActivityLog).toHaveBeenLastCalledWith(80, 164);
    expect(h.bindings.setRecoveryHistoryPage).toHaveBeenLastCalledWith(2);
    await h.refresh();
    expect(h.bindings.api.mutationActivityLog).toHaveBeenLastCalledWith(80, 164);
    h.bindings.api.appRemovalsList.mockRejectedValueOnce(new Error("history busy"));
    expect(await h.refresh({ cursors: [null, 164, 84] })).toBe(false);
    expect(h.bindings.recoveryHistoryCursorsRef.current).toEqual([null, 164]);
    expect(h.bindings.setRecoveryHistoryPage).toHaveBeenLastCalledWith(2);
  });

  it("ignores a slower old page without clearing a newer request's loading state", async () => {
    const h = harness();
    const oldList = deferred<Removal[]>();
    const newList = deferred<Removal[]>();
    h.bindings.api.appRemovalsList.mockImplementationOnce(() => oldList.promise).mockImplementationOnce(() => newList.promise);
    const oldPage = h.refresh({ cursors: [null, 164] });
    const newPage = h.refresh({ cursors: [null] });
    oldList.resolve([]);
    expect(await oldPage).toBe(false);
    expect(h.bindings.setRecoveryHistoryLoading).toHaveBeenLastCalledWith(true);
    newList.resolve([]);
    expect(await newPage).toBe(true);
    expect(h.bindings.setMutationActivity).toHaveBeenCalledOnce();
    expect(h.bindings.recoveryHistoryCursorsRef.current).toEqual([null]);
    expect(h.bindings.setRecoveryHistoryLoading).toHaveBeenLastCalledWith(false);
  });
});

describe("AI-app restore results and partial refresh", () => {
  it.each(["recovery", "undo"])("keeps confirmed %s success, clears only its Undo and hides its old action when refresh fails", async (entry) => {
    const h = harness();
    h.bindings.api.appRemovalsList.mockRejectedValue(new Error("list busy"));
    await (entry === "undo" ? h.runUndo() : h.restore("A", "Project A"));
    expect(h.bindings.api.appRemovalRestore).toHaveBeenCalledExactlyOnceWith("A");
    expect(h.undo).toBeNull();
    expect(h.removals.map((row) => row.id)).toEqual(["B"]);
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("Restored Project A to its AI apps' project lists"));
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("Press Refresh to update it; don't restore this project again"));
    expect(h.bindings.setStatusText.mock.calls.flat().join(" ")).not.toMatch(/Could not (undo|restore)|Couldn't (fully )?(undo|restore)/);
  });

  it("does not clear another project's Undo when a recorded restore succeeds", async () => {
    const h = harness();
    h.bindings.setAppRemovalUndo({ id: "B", name: "Project B" });
    await h.restore("A", "Project A");
    expect(h.undo?.id).toBe("B");
    expect(h.removals.map((row) => row.id)).toEqual(["B"]);
  });

  it("retains Undo and reloads the remaining records when the command reports a partial restore", async () => {
    const h = harness();
    h.bindings.api.appRemovalRestore.mockRejectedValue(new Error("Restored what it could; one item remains"));
    await h.runUndo();
    expect(h.undo?.id).toBe("A");
    expect(h.removals.map((row) => row.id)).toEqual(["A", "B"]);
    expect(h.bindings.api.appRemovalsList).toHaveBeenCalledOnce();
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("Some may already be back"));
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("check what's left before you try again"));
    expect(h.bindings.setStatusText.mock.calls.flat().join(" ")).not.toContain("Restored Project A to its AI apps");
  });

  it("does not turn a partial command result into claimed success when reconciliation also fails", async () => {
    const h = harness();
    h.bindings.api.appRemovalRestore.mockRejectedValue(new Error("one item remains"));
    h.bindings.api.appRemovalsList.mockRejectedValue(new Error("history unavailable"));
    await h.restore("A", "Project A");
    expect(h.undo?.id).toBe("A");
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("Couldn't fully restore Project A"));
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("history unavailable"));
  });

  it("does nothing when there is no captured Undo target", async () => {
    const h = harness();
    h.bindings.setAppRemovalUndo(null);
    await h.runUndo();
    expect(h.bindings.api.appRemovalRestore).not.toHaveBeenCalled();
    expect(h.bindings.api.appRemovalsList).not.toHaveBeenCalled();
  });
});

describe("AI-app restore request identity and list epochs", () => {
  it("does not clear or overwrite a new Undo B while a captured Undo A completes", async () => {
    const h = harness();
    const a = deferred<undefined>();
    h.bindings.api.appRemovalRestore.mockImplementation(() => a.promise);
    const pending = h.runUndo();
    await h.remove({ id: 2, name: "Project B" });
    a.resolve(undefined);
    await pending;
    expect(h.bindings.api.appRemovalRestore).toHaveBeenCalledExactlyOnceWith("A");
    expect(h.undo?.id).toBe("B");
    expect(h.removals.map((row) => row.id)).toEqual(["B"]);
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("Removed Project B from Cursor"));
  });

  it("allows a late older mutation to refresh real history without overwriting the newer request's feedback", async () => {
    const h = harness();
    const a = deferred<undefined>();
    h.bindings.api.appRemovalRestore.mockImplementation((id) => id === "A" ? a.promise : Promise.resolve(undefined));
    const pendingA = h.restore("A", "Project A");
    await h.restore("B", "Project B");
    a.resolve(undefined);
    await pendingA;
    expect(h.removals).toEqual([]);
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith("Restored Project B to its AI apps' project lists. Reopen the app to see it.");
    expect(h.bindings.appRemovalStateRef.current.list).toBe(4);
  });

  it("does not reinsert a restored action from a recovery refresh started before the mutation", async () => {
    const h = harness();
    const oldList = deferred<Removal[]>();
    h.bindings.api.appRemovalsList.mockImplementationOnce(() => oldList.promise);
    const oldRefresh = h.refresh();
    await h.restore("A", "Project A");
    oldList.resolve([removal("A"), removal("B")]);
    expect(await oldRefresh).toBe(false);
    expect(h.removals.map((row) => row.id)).toEqual(["B"]);
    expect(h.bindings.setMutationActivity).not.toHaveBeenCalled();
  });

  it("also invalidates a recovery read started while the mutation was still pending", async () => {
    const h = harness();
    const command = deferred<undefined>();
    const oldList = deferred<Removal[]>();
    h.bindings.api.appRemovalRestore.mockImplementationOnce(() => command.promise);
    const restoring = h.restore("A", "Project A");
    h.bindings.api.appRemovalsList.mockImplementationOnce(() => oldList.promise);
    const oldRefresh = h.refresh();
    command.resolve(undefined);
    await restoring;
    oldList.resolve([removal("A"), removal("B")]);
    expect(await oldRefresh).toBe(false);
    expect(h.removals.map((row) => row.id)).toEqual(["B"]);
    expect(h.bindings.setMutationActivity).not.toHaveBeenCalled();
  });

  it("ignores an old recovery refresh error after the list generation changed", async () => {
    const h = harness();
    const oldList = deferred<Removal[]>();
    h.bindings.api.appRemovalsList.mockImplementationOnce(() => oldList.promise);
    const oldRefresh = h.refresh();
    await h.restore("A", "Project A");
    oldList.reject(new Error("old list request failed"));
    expect(await oldRefresh).toBe(false);
    expect(h.bindings.setMutationMessage).not.toHaveBeenCalled();
  });

  it("does not reinsert a restored row from the original removal's late list response", async () => {
    const h = harness();
    const oldList = deferred<Removal[]>();
    const listStarted = deferred<undefined>();
    h.bindings.api.appRemovalsList.mockImplementationOnce(() => { listStarted.resolve(undefined); return oldList.promise; });
    const removing = h.remove({ id: 1, name: "Project A" });
    await listStarted.promise;
    await h.restore("A", "Project A");
    oldList.resolve([removal("A"), removal("B")]);
    expect(await removing).toBe(true);
    expect(h.removals.map((row) => row.id)).toEqual(["B"]);
    expect(h.undo).toBeNull();
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith("Restored Project A to its AI apps' project lists. Reopen the app to see it.");
  });

  it("keeps a newer Undo if an older removal finishes with no matching app registrations", async () => {
    const h = harness();
    const oldCommand = deferred<Removal>();
    h.bindings.api.removeProjectFromApps.mockImplementationOnce(() => oldCommand.promise);
    const removingA = h.remove({ id: 1, name: "Project A" });
    await h.remove({ id: 2, name: "Project B" });
    oldCommand.resolve({ ...removal("A"), records: [] });
    expect(await removingA).toBe(true);
    expect(h.undo?.id).toBe("B");
    expect(h.bindings.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("Removed Project B from Cursor"));
  });

  it("suppresses stale feedback after leaving the context but retains the known completed restore", async () => {
    const h = harness();
    const pendingCommand = deferred<undefined>();
    h.bindings.api.appRemovalRestore.mockImplementation(() => pendingCommand.promise);
    const restoring = h.restore("A", "Project A");
    h.bindings.mutationRestoreScopeRef.current = {};
    pendingCommand.resolve(undefined);
    await restoring;
    expect(h.bindings.setStatusText).not.toHaveBeenCalled();
    expect(h.undo).toBeNull();
    expect(h.removals.map((row) => row.id)).toEqual(["B"]);
  });

  it("does not publish a late refresh warning into another context", async () => {
    const h = harness();
    h.bindings.api.appRemovalsList.mockImplementation(async () => {
      h.bindings.mutationRestoreScopeRef.current = {};
      throw new Error("late list error");
    });
    await h.restore("A", "Project A");
    expect(h.bindings.setStatusText).toHaveBeenCalledExactlyOnceWith("Restored Project A to its AI apps' project lists. Reopen the app to see it.");
  });
});
