// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import {
  api,
  browserMutationAcceptanceEnabled,
  call,
  createLazyAsyncApi,
  optionalCommand
} from "../api";
import type { OperationPlan } from "../types";

afterEach(() => {
  invokeMock.mockReset();
  vi.unstubAllGlobals();
});

describe("lazy fixture API boundary", () => {
  it("stops a running orphan search using only its own native resource", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    const controller = new AbortController();
    const filters = { projectId: 7 };
    const emptyResult = { candidates: [], total: 0 };
    let finishSearch!: (result: typeof emptyResult) => void;
    const result = new Promise<typeof emptyResult>(resolve => { finishSearch = resolve; });
    invokeMock.mockResolvedValueOnce(42).mockReturnValueOnce(result).mockResolvedValueOnce(undefined);

    const pending = api.orphanAssetCandidates(filters, controller.signal);
    await vi.waitFor(() => expect(invokeMock).toHaveBeenCalledWith("orphan_asset_candidates", { filters, searchId: 42 }));
    controller.abort();
    const stopped = expect(pending).rejects.toHaveProperty("name", "AbortError");
    finishSearch(emptyResult);
    await stopped;
    expect(invokeMock.mock.calls).toEqual([
      ["orphan_asset_search_prepare", undefined],
      ["orphan_asset_candidates", { filters, searchId: 42 }],
      ["orphan_asset_search_cancel", { searchId: 42 }]
    ]);
  });

  it("releases a prepared orphan search if stopped before its query starts", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    const controller = new AbortController();
    let finishPreparation!: (id: number) => void;
    const prepared = new Promise<number>(resolve => { finishPreparation = resolve; });
    invokeMock.mockReturnValueOnce(prepared).mockResolvedValueOnce(undefined);

    const pending = api.orphanAssetCandidates({ projectId: 1 }, controller.signal);
    controller.abort();
    const stopped = expect(pending).rejects.toHaveProperty("name", "AbortError");
    finishPreparation(43);
    await stopped;
    expect(invokeMock.mock.calls).toEqual([
      ["orphan_asset_search_prepare", undefined],
      ["orphan_asset_search_cancel", { searchId: 43 }]
    ]);
  });

  it("sends independent cursors and a bounded limit for older Recovery inventories", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "" } });
    invokeMock.mockResolvedValue({});
    await api.mutationActivityLog(80, 42);
    await api.mutationActivityLog(80, null, 24);
    await api.mutationActivityLog(80, null, null, 12);
    expect(invokeMock.mock.calls).toEqual([
      ["mutation_activity_log", { limit: 80, storedBeforeId: 42, backupBeforeId: null, operationBeforeId: null }],
      ["mutation_activity_log", { limit: 80, storedBeforeId: null, backupBeforeId: 24, operationBeforeId: null }],
      ["mutation_activity_log", { limit: 80, storedBeforeId: null, backupBeforeId: null, operationBeforeId: 12 }]
    ]);
  });

  it("does not run the loader on property access and loads it only once on invocation", async () => {
    let loadCount = 0;
    const concrete = {
      factor: 2,
      async multiply(value: number) {
        return this.factor * value;
      }
    };
    const lazy = createLazyAsyncApi(async () => {
      loadCount += 1;
      return concrete;
    });

    const detachedMethod = lazy.multiply;
    expect(loadCount).toBe(0);

    await expect(detachedMethod(3)).resolves.toBe(6);
    await expect(lazy.multiply(4)).resolves.toBe(8);
    expect(loadCount).toBe(1);
  });

  it("retries the loader after a rejected attempt and memoizes the successful retry", async () => {
    let loadCount = 0;
    const lazy = createLazyAsyncApi(async () => {
      loadCount += 1;
      if (loadCount === 1) {
        throw new Error("temporary chunk failure");
      }
      return {
        async value() {
          return "available";
        }
      };
    });

    await expect(lazy.value()).rejects.toThrow("temporary chunk failure");
    await expect(lazy.value()).resolves.toBe("available");
    await expect(lazy.value()).resolves.toBe("available");
    expect(loadCount).toBe(2);
  });

  it("is not thenable and does not load fixtures during object introspection", async () => {
    let loadCount = 0;
    const lazy = createLazyAsyncApi(async () => {
      loadCount += 1;
      return {
        async value() {
          return "available";
        }
      };
    });

    const resolved = await Promise.resolve(lazy);
    expect(resolved).toBe(lazy);
    expect(JSON.stringify(lazy)).toBe("{}");
    expect(String(lazy)).toBe("[object Object]");
    expect(Reflect.get(lazy, Symbol.toStringTag)).toBeUndefined();
    expect(loadCount).toBe(0);
  });

  it("does not invoke a fallback after a successful Tauri command", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockResolvedValue("desktop result");
    const fallback = vi.fn(async () => "fixture result");

    await expect(call("example_command", undefined, fallback)).resolves.toBe("desktop result");
    expect(invokeMock).toHaveBeenCalledWith("example_command", undefined);
    expect(fallback).not.toHaveBeenCalled();
  });

  it("falls back only for the exact missing Tauri command, not domain not-found errors", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    const fallback = vi.fn(async () => "fallback result");

    invokeMock.mockRejectedValueOnce(new Error("Project was not found."));
    await expect(optionalCommand("recovery_pending", undefined, fallback)).rejects.toThrow("Project was not found.");
    expect(fallback).not.toHaveBeenCalled();

    invokeMock.mockRejectedValueOnce("Command recovery_pending not found");
    await expect(optionalCommand("recovery_pending", undefined, fallback)).resolves.toBe("fallback result");
    expect(fallback).toHaveBeenCalledTimes(1);
  });

  it("uses the real compatible project command when a native backend lacks the lightweight variant", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "?acceptanceMutation=fixture" } });
    const nativeProjects = [{ id: 7001, name: "Native result", path: "C:\\synthetic-test-root\\project", source: "folder", contextCount: 0, pinned: false, scanState: "scanned" }];
    invokeMock.mockImplementation((command: string) => {
      if (command === "projects_list_lite") return Promise.reject("Command projects_list_lite not found");
      if (command === "projects_list") return Promise.resolve(nativeProjects);
      return Promise.reject(new Error(`Unexpected command: ${command}`));
    });

    await expect(api.projectsListLite()).resolves.toBe(nativeProjects);
    expect(invokeMock.mock.calls.map(([command]) => command)).toEqual(["projects_list_lite", "projects_list"]);
  });

  it("does not replace native project failures or an absent compatible command with demos", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    const inventoryError = new Error("Native inventory could not be read.");
    invokeMock.mockRejectedValueOnce(inventoryError);
    await expect(api.projectsListLite()).rejects.toBe(inventoryError);
    expect(invokeMock).toHaveBeenCalledTimes(1);

    invokeMock.mockReset().mockImplementation((command: string) => Promise.reject(`Command ${command} not found`));
    await expect(api.projectsListLite()).rejects.toBe("Command projects_list not found");
    expect(invokeMock.mock.calls.map(([command]) => command)).toEqual(["projects_list_lite", "projects_list"]);

    invokeMock.mockReset()
      .mockRejectedValueOnce("Command projects_list_lite not found")
      .mockRejectedValueOnce(inventoryError);
    await expect(api.projectsListLite()).rejects.toBe(inventoryError);
  });

  it("keeps an empty native snapshot distinct from an unavailable command or read failure", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "?acceptanceMutation=fixture" } });
    invokeMock.mockResolvedValueOnce(null);
    await expect(api.readDiscoverySnapshot()).resolves.toBeNull();

    invokeMock.mockRejectedValueOnce("Command read_discovery_snapshot not found");
    await expect(api.readDiscoverySnapshot()).rejects.toThrow("saved discovery snapshot is unavailable in this backend");

    const readError = new Error("Native snapshot could not be read.");
    invokeMock.mockRejectedValueOnce(readError);
    await expect(api.readDiscoverySnapshot()).rejects.toBe(readError);
    expect(invokeMock.mock.calls.map(([command]) => command)).toEqual([
      "read_discovery_snapshot", "read_discovery_snapshot", "read_discovery_snapshot"
    ]);
  });

  it("preserves browser-only snapshot and project fixtures", async () => {
    vi.stubGlobal("window", { location: { search: "" } });
    const snapshot = JSON.stringify({ source: "synthetic browser test" });
    await api.cacheDiscoverySnapshot(snapshot);
    await expect(api.readDiscoverySnapshot()).resolves.toBe(snapshot);
    const projects = await api.projectsListLite();
    expect(projects.length).toBeGreaterThan(0);
    expect(projects.every((project) => project.source === "fixture" && project.path.startsWith("fixture://"))).toBe(true);
    await api.cacheDiscoverySnapshot("");
    expect(invokeMock).not.toHaveBeenCalled();
  });

  it("does not simulate native snapshot persistence or alter the browser cache", async () => {
    vi.stubGlobal("window", { location: { search: "" } });
    const browserSnapshot = JSON.stringify({ source: "browser snapshot remains separate" });
    await api.cacheDiscoverySnapshot(browserSnapshot);
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "?acceptanceMutation=fixture" } });
    invokeMock.mockRejectedValueOnce("Command cache_discovery_snapshot not found");
    await expect(api.cacheDiscoverySnapshot("native inventory")).rejects.toThrow("Saving the discovery snapshot is unavailable");
    const persistError = new Error("Native cache could not be persisted.");
    invokeMock.mockRejectedValueOnce(persistError);
    await expect(api.cacheDiscoverySnapshot("native inventory")).rejects.toBe(persistError);
    invokeMock.mockResolvedValueOnce(undefined);
    await expect(api.cacheDiscoverySnapshot("native inventory")).resolves.toBeUndefined();
    expect(invokeMock.mock.calls.map(([command]) => command)).toEqual([
      "cache_discovery_snapshot", "cache_discovery_snapshot", "cache_discovery_snapshot"
    ]);
    vi.stubGlobal("window", { location: { search: "" } });
    await expect(api.readDiscoverySnapshot()).resolves.toBe(browserSnapshot);
    await api.cacheDiscoverySnapshot("");
  });

  it("uses small disabled-edition fallbacks for mutation startup probes", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockImplementation((command: string) => Promise.reject(`Command ${command} not found`));

    await expect(api.mutationModeStatus()).resolves.toBe(false);
    await expect(api.mutationFinalRemoveEnabled()).resolves.toBe(false);
    await expect(api.recoveryPending()).resolves.toEqual({
      enabled: false,
      pending: false,
      operations: [],
      message: "This version of Code Hangar doesn't include file actions, so there's no unfinished action to check."
    });
    await expect(api.mutationActivityLog()).resolves.toEqual({
      enabled: false,
      operations: [],
      items: [],
      backups: [],
      storedEntries: [],
      restorableEntriesTotal: 0,
      storedEntriesTotal: 0,
      message: "This version of Code Hangar doesn't include file actions, so it has no past actions to show."
    });
    await expect(api.mutationRecoveryDashboard()).resolves.toMatchObject({
      available: false,
      finalRemove: { state: "unknown" }
    });
    await expect(api.mutationRecoveryDashboard()).resolves.toHaveProperty(
      "message",
      expect.stringContaining("can't confirm whether a permanent delete is running or was interrupted")
    );
    await expect(api.mutationFinalRemovePreview({ kind: "allEligible" })).rejects.toThrow(
      "can't delete a whole project or a list of files permanently"
    );
  });

  it("enables mutation acceptance only for the explicit browser development fixture", async () => {
    vi.stubGlobal("window", { location: { search: "?acceptanceMutation=fixture" } });

    expect(browserMutationAcceptanceEnabled()).toBe(true);
    await expect(api.mutationModeStatus()).resolves.toBe(true);
    expect(browserMutationAcceptanceEnabled("?acceptanceMutation=true")).toBe(false);

    vi.stubGlobal("window", {
      __TAURI_INTERNALS__: {},
      location: { search: "?acceptanceMutation=fixture" }
    });
    expect(browserMutationAcceptanceEnabled()).toBe(false);
  });

  it("uses a digest-bound one-shot synthetic batch in browser fixture mode", async () => {
    await expect(api.mutationRecoveryDashboard()).resolves.toMatchObject({
      available: true,
      finalRemove: { state: "idle", jobId: null }
    });
    const preview = await api.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    expect(preview).toMatchObject({ maxDeleteObjects: 2, blockedObjects: 1, archivesRetained: true });
    expect(preview.previewDigest).toMatch(/^v2:[0-9a-f]{64}$/u);
    const confirmation = await api.mutationFinalRemoveConfirm(
      preview.previewId,
      preview.previewDigest,
      preview.eligibleTopologyGroupIds
    );
    expect(confirmation.token).toMatch(/^[0-9a-f]{64}$/u);
    const request = {
      previewId: preview.previewId,
      previewDigest: preview.previewDigest,
      selectedTopologyGroupIds: preview.eligibleTopologyGroupIds,
      confirmationToken: confirmation.token
    };
    const started = await api.mutationFinalRemoveBatchStart(request);
    const status = await api.mutationFinalRemoveBatchStatus(started.jobId);
    expect(status.result).toMatchObject({ status: "completed", archiveRetained: true });
    await expect(api.mutationFinalRemoveBatchStart(request)).rejects.toThrow("missing, expired or bound to another preview");
  });

  it("rejects topology authority copied from a different fixture preview", async () => {
    const markdownPreview = await api.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-markdown-project" });
    const gitPreview = await api.mutationFinalRemovePreview({ kind: "project", groupId: "fixture-git-project" });
    await expect(api.mutationFinalRemoveConfirm(
      markdownPreview.previewId,
      markdownPreview.previewDigest,
      gitPreview.eligibleTopologyGroupIds
    )).rejects.toThrow("no eligible topology groups");
    await expect(api.mutationFinalRemoveConfirm(
      markdownPreview.previewId,
      `v2:${"f".repeat(64)}`,
      markdownPreview.eligibleTopologyGroupIds
    )).rejects.toThrow("no longer valid");
  });

  it("keeps fixtures behind a local dynamic import in the source graph", () => {
    const source = readFileSync(new URL("../api.ts", import.meta.url), "utf8");

    expect(source).not.toMatch(/import\s+\{\s*fixtureApi\s*\}\s+from\s+["']\.\/fixtures["']/u);
    expect(source).toContain('import("./fixtures")');
    expect(source).not.toContain("fixtureApi.mutationModeStatus");
    expect(source).not.toContain("fixtureApi.mutationFinalRemoveEnabled");
    expect(source).not.toContain("fixtureApi.recoveryPending");
    expect(source).not.toContain("fixtureApi.mutationActivityLog");
  });
});

// Review & clean › Delete (final plan §3). The wrappers must send exactly the
// argument shapes the Rust commands take, must never let a desktop build fall
// back to the rehearsal fixture, and must never ask to delete an example project.
describe("Review & clean delete commands", () => {
  const realPlan = {
    planId: "plan-7",
    schema: "operation_plan/1",
    target: { nodeId: 7, projectId: 3, kind: "directory", path: "C:\\Projects\\Payments API", displayName: "Payments API" },
    targetFingerprint: "fingerprint-7"
  } as unknown as OperationPlan;
  const examplePlan = {
    planId: "plan-example",
    schema: "operation_plan/1",
    target: { nodeId: 1, projectId: 1, kind: "project", path: "fixture://markdown-project", displayName: "Example docs project" },
    targetFingerprint: "fixture:1"
  } as unknown as OperationPlan;
  const confirmRequest = {
    previewId: "preview-1",
    digest: `v2:${"a".repeat(64)}`,
    mode: "noBackup",
    shownCount: 1240,
    acknowledged: true
  } as const;
  const startRequest = {
    grant: "b".repeat(64),
    previewId: "preview-1",
    digest: `v2:${"a".repeat(64)}`,
    mode: "noBackup"
  } as const;

  // Every new command, how the wrapper is called, and the arguments the backend must receive.
  const commands: Array<{ command: string; run: () => Promise<unknown>; args: Record<string, unknown> | undefined; unavailable: string }> = [
    {
      command: "mutation_delete_check",
      run: () => api.mutationDeleteCheck(realPlan, "noBackup"),
      args: { request: { plan: realPlan, mode: "noBackup", backupId: null } },
      unavailable: "This version of Code Hangar can't delete files from Review & clean. Nothing was deleted."
    },
    {
      command: "mutation_delete_confirm",
      run: () => api.mutationDeleteConfirm({ ...confirmRequest }),
      args: { ...confirmRequest },
      unavailable: "This version of Code Hangar can't delete files from Review & clean. Nothing was deleted."
    },
    {
      command: "mutation_delete_start",
      run: () => api.mutationDeleteStart({ ...startRequest }),
      args: { ...startRequest },
      unavailable: "This version of Code Hangar can't delete files from Review & clean. Nothing was deleted."
    },
    {
      command: "mutation_backup_folder_check",
      run: () => api.mutationBackupFolderCheck(realPlan, "D:\\Backups\\Payments API"),
      args: { plan: realPlan, destination: "D:\\Backups\\Payments API" },
      unavailable: "This version of Code Hangar can't delete files from Review & clean. Nothing was deleted."
    },
    {
      command: "mutation_backup_folder_reveal",
      run: () => api.mutationBackupFolderReveal(9),
      args: { backupId: 9 },
      unavailable: "This version of Code Hangar can't show the backup folder. Nothing changed."
    },
    {
      command: "mutation_recycle_bin_open",
      run: () => api.mutationRecycleBinOpen(),
      args: undefined,
      unavailable: "This version of Code Hangar can't open the Recycle Bin. Nothing changed."
    },
    {
      command: "mutation_recycle_status",
      run: () => api.mutationRecycleStatus(12),
      args: { operationId: 12 },
      unavailable: "This version of Code Hangar can't check the Recycle Bin. Nothing changed."
    }
  ];

  it("sends the exact argument shapes the desktop commands take", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockResolvedValue({});

    for (const { command, run, args } of commands) {
      invokeMock.mockClear();
      await run();
      expect(invokeMock).toHaveBeenCalledTimes(1);
      expect(invokeMock.mock.calls[0][0]).toBe(command);
      expect(invokeMock.mock.calls[0][1]).toStrictEqual(args);
    }

    invokeMock.mockClear();
    await api.mutationDeleteCheck(realPlan, "backupThenDelete", 42);
    expect(invokeMock.mock.calls[0]).toStrictEqual(["mutation_delete_check", { request: { plan: realPlan, mode: "backupThenDelete", backupId: 42 } }]);

    // Only the local warning-button gesture returns this exact backend capability. A normal
    // recheck omits it, and the retired boolean cannot appear in the strict request object.
    const capability = { challenge: "a".repeat(64), generation: 7 };
    invokeMock.mockClear();
    await api.mutationDeleteCheck(realPlan, "noBackup", null, true, undefined, capability);
    expect(invokeMock.mock.calls[0]).toStrictEqual(["mutation_delete_check", {
      request: {
        plan: realPlan,
        mode: "noBackup",
        backupId: null,
        pastLinkHold: true,
        linkHoldApproval: capability
      }
    }]);
    expect(JSON.stringify(invokeMock.mock.calls[0][1])).not.toContain("approveLinkHold");

    // Only the fields of the contract travel, whatever else the caller's object carries.
    invokeMock.mockClear();
    await api.mutationDeleteConfirm({ ...confirmRequest, acknowledged: false, extra: "not sent" } as unknown as typeof confirmRequest);
    expect(invokeMock.mock.calls[0][1]).toStrictEqual({ ...confirmRequest, acknowledged: false });
  });

  it("adds the delete purpose to a backup only when asked, leaving backup-and-move arguments unchanged", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockResolvedValue({ backupId: 1, manifestPath: "", totalBytes: 0, verified: true, itemCount: 0 });

    await api.mutationBackupStart(realPlan, "D:\\Backups", "standard", false, false, "one-use");
    expect(invokeMock.mock.calls[0]).toStrictEqual(["mutation_backup_start", {
      plan: realPlan,
      destinationRoot: "D:\\Backups",
      level: "standard",
      allowSameVolume: false,
      includeProtected: false,
      token: "one-use"
    }]);

    await api.mutationBackupStart(realPlan, "D:\\Backups", "standard", true, false, "one-use", "delete");
    expect(invokeMock.mock.calls[1]).toStrictEqual(["mutation_backup_start", {
      plan: realPlan,
      destinationRoot: "D:\\Backups",
      level: "standard",
      allowSameVolume: true,
      includeProtected: false,
      token: "one-use",
      purpose: "delete"
    }]);
  });

  it("never substitutes a rehearsal result when the desktop backend lacks a command", async () => {
    // Even with the acceptance query present, the desktop app never uses the fixture.
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "?acceptanceMutation=fixture" } });
    invokeMock.mockImplementation((command: string) => Promise.reject(`Command ${command} not found`));

    for (const { command, run, unavailable } of commands) {
      invokeMock.mockClear();
      await expect(run(), command).rejects.toThrow(unavailable);
      expect(invokeMock.mock.calls.map(([called]) => called)).toEqual([command]);
    }
  });

  it("passes the backend's own refusals through unchanged", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    const refusal = new Error("Files changed since the cleanup check. Nothing was deleted.");
    invokeMock.mockRejectedValue(refusal);

    for (const { run } of commands) {
      await expect(run()).rejects.toBe(refusal);
    }
  });

  it("never asks the desktop backend to delete an example project", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockResolvedValue({});

    await expect(api.mutationDeleteCheck(examplePlan, "noBackup")).rejects.toThrow(
      "Example projects aren't real folders, so there's nothing to delete. Nothing changed."
    );
    await expect(api.mutationDeleteCheck(examplePlan, "backupThenDelete", 3)).rejects.toThrow("Example projects aren't real folders");
    await expect(api.mutationBackupFolderCheck(examplePlan, "D:\\Backups")).rejects.toThrow("Example projects aren't real folders");
    expect(invokeMock).not.toHaveBeenCalled();
  });

  it("keeps the delete rehearsal behind the explicit browser acceptance mode", async () => {
    vi.stubGlobal("window", { location: { search: "" } });
    const plan = await api.operationPlanBuild(2, "Delete");

    for (const { command, run } of commands.filter(({ command }) => command !== "mutation_backup_folder_reveal" && command !== "mutation_recycle_bin_open")) {
      await expect(run(), command).rejects.toThrow("Deleting files works only in the Code Hangar app, not in this browser preview. Nothing was deleted.");
    }
    await expect(api.mutationDeleteCheck(plan, "noBackup")).rejects.toThrow("works only in the Code Hangar app");
    await expect(api.mutationBackupFolderReveal(1)).rejects.toThrow("Showing the backup folder works only in the Code Hangar app");
    await expect(api.mutationRecycleBinOpen()).rejects.toThrow("Opening the Recycle Bin works only in the Code Hangar app");

    // Acceptance mode still can't open Windows folders from a browser.
    vi.stubGlobal("window", { location: { search: "?acceptanceMutation=fixture" } });
    await expect(api.mutationBackupFolderReveal(1)).rejects.toThrow("Showing the backup folder works only in the Code Hangar app");
    await expect(api.mutationRecycleBinOpen()).rejects.toThrow("Opening the Recycle Bin works only in the Code Hangar app");
    expect(invokeMock).not.toHaveBeenCalled();
  });

  it("rehearses check, confirm and start without changing an example project", async () => {
    vi.stubGlobal("window", { location: { search: "?acceptanceMutation=fixture" } });
    const projectsBefore = await api.projectsList();
    const treeBefore = await api.projectNavTree(2);
    const plan = await api.operationPlanBuild(2, "Delete");

    const check = await api.mutationDeleteCheck(plan, "noBackup");
    expect(check.blocker ?? null).toBeNull();
    expect(check.kept).toHaveLength(1);
    expect(check.kept[0].reason).toBe("private");
    expect(check.kept[0].count).toBe(3);
    expect(check.previewId).toMatch(/^fixture-review-delete:[0-9a-f]{64}$/u);
    expect(check.digest).toMatch(/^v2:[0-9a-f]{64}$/u);
    const request = {
      previewId: check.previewId!,
      digest: check.digest!,
      mode: "noBackup" as const,
      shownCount: check.ready.files,
      acknowledged: false
    };

    await expect(api.mutationDeleteConfirm(request)).rejects.toThrow("can't be recovered. Nothing was deleted.");
    const grant = await api.mutationDeleteConfirm({ ...request, acknowledged: true });
    expect(grant.grant).toMatch(/^[0-9a-f]{64}$/u);

    const startRequest = { grant: grant.grant, previewId: request.previewId, digest: request.digest, mode: request.mode };
    const summary = await api.mutationDeleteStart(startRequest);
    expect(summary).toMatchObject({
      mode: "noBackup",
      doneFiles: check.ready.files,
      stopped: false,
      outcomeUnknown: false,
      folderEmpty: false,
      failed: []
    });
    await expect(api.mutationDeleteStart(startRequest)).rejects.toThrow("missing, expired or for another list");

    expect(await api.projectsList()).toEqual(projectsBefore);
    expect(await api.projectNavTree(2)).toEqual(treeBefore);
    expect(invokeMock).not.toHaveBeenCalled();
  });

  it("routes every delete command through the desktop-only path, never a plain fixture call", () => {
    const source = readFileSync(new URL("../api.ts", import.meta.url), "utf8");

    for (const { command } of commands) {
      expect(source).toContain(`"${command}"`);
    }
    for (const type of ["DeleteCheck", "DeleteGrant", "DeleteSummary", "BackupFolderCheck", "RecycleStatusCount[]"]) {
      expect(source).not.toContain(`call<${type}>`);
      expect(source).toContain(`desktopOnlyCommand<${type}>`);
    }
    for (const member of ["mutationDeleteCheck", "mutationDeleteConfirm", "mutationDeleteStart", "mutationBackupFolderCheck", "mutationRecycleStatus"]) {
      expect(source).toContain(`reviewDeleteFixture(() => fixtureApi.${member}(`);
    }
  });
});
