// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import * as backendMessage from "../backendMessage";
import { createProjectListOrder } from "../projectListOrder";
import { SCAN_TOTALS_HELP, scanProgressParts } from "../scanProgress";
import { initialProjectWorkspaceState, projectWorkspaceReducer } from "../useProjectWorkspace";
import type { NavItem, ProjectSummary, ScanStatus } from "../types";

// Native QA 2026-09-24 (B1, B2, B6): numbers that were shown once and never
// recomputed. A project just added showed "Out of date" and "4 of 0 project
// docs" after its scan had finished; a saved file kept its old size; a finished
// scan said "0s so far" and called 5 files and 3 folders "8 files".

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

/** Runs a real App callback, sliced between its own marker and the next one. */
function appCallback<T>(name: string, nextName: string, bindings: Record<string, unknown>): T {
  const start = app.indexOf(`const ${name} = useCallback`);
  const end = app.indexOf(`const ${nextName} = useCallback`, start);
  if (start < 0 || end < 0) throw new Error(`Missing callback boundary for ${name}`);
  const { outputText } = ts.transpileModule(app.slice(start, end), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
  });
  const scope = { ...backendMessage, ...bindings };
  const create = new Function(...Object.keys(scope), "useCallback", `${outputText}\nreturn ${name};`);
  return create(...Object.values(scope), (callback: unknown) => callback) as T;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

function project(overrides: Partial<ProjectSummary>): ProjectSummary {
  return {
    id: 21, name: "notes-app", path: "C:\\QA\\notes-app", source: "scan", contextCount: 0, pinned: false,
    scanState: "outdated", scanRootId: 7, isCurrent: false, app: null, apps: [], ...overrides
  } as ProjectSummary;
}

describe("the project list read while a scan runs never replaces the one read after it", () => {
  it("keeps the newer list when the older read finishes last", () => {
    const order = createProjectListOrder();
    const duringScan = order.issue();
    const afterScan = order.issue();
    expect(order.accept(afterScan)).toBe(true);
    expect(order.accept(duringScan)).toBe(false);
  });

  it("applies reads that finish in the order they started, as before", () => {
    const order = createProjectListOrder();
    const first = order.issue();
    const second = order.issue();
    expect(order.accept(first)).toBe(true);
    expect(order.accept(second)).toBe(true);
    expect(order.accept(order.issue())).toBe(true);
  });

  // The path the app really takes: Add to Code Hangar starts the scan and reads
  // the list; the scan poll sees the scan end and runs refreshAfterScanFinish,
  // which reads the list again through loadProjects.
  function addThenFinishHarness() {
    let projects: ProjectSummary[] = [];
    const setProjects = (next: ProjectSummary[] | ((current: ProjectSummary[]) => ProjectSummary[])) => {
      projects = typeof next === "function" ? next(projects) : next;
    };
    const liteRead = deferred<ProjectSummary[]>();
    const api = {
      rootsAdd: vi.fn(async () => ({ id: 7, path: "C:\\QA\\notes-app", enabled: true })),
      projectsListLite: vi.fn(() => liteRead.promise),
      projectsList: vi.fn(async () => [project({ scanState: "scanned", contextCount: 4 })])
    };
    const projectListOrderRef = { current: createProjectListOrder() };
    const shared = { api, projectListOrderRef, setProjects, setProjectsFromCache: vi.fn(), setStatusText: vi.fn() };
    const add = appCallback<(candidate: unknown) => Promise<void>>("addDiscoveryCandidateAsRoot", "addVisibleDiscoveryCandidatesAsRoots", {
      ...shared,
      markSessionInventoryNeedsRefresh: vi.fn(),
      markDiscoveryCandidatesRegistered: vi.fn(),
      setRecentlyAddedCandidatePaths: vi.fn(),
      setRoots: vi.fn(),
      startInventoryForRoots: vi.fn(async () => ({ jobId: "scan-1", state: "running", message: "Counting files…" })),
      refreshSideData: vi.fn(async () => undefined)
    });
    const loadProjects = appCallback<() => Promise<void>>("loadProjects", "loadProjectsLite", {
      ...shared,
      selectedProjectId: 21,
      visibleProjects: (list: ProjectSummary[]) => list,
      showDemoProjects: true,
      beginProject: vi.fn(),
      setSelectedProjectId: vi.fn()
    });
    const refreshAfterScanFinish = appCallback<() => Promise<void>>("refreshAfterScanFinish", "prepareDiscoverScope", {
      ...shared,
      loadProjects,
      setBackgroundStatus: vi.fn(),
      previewCacheRef: { current: new Map() },
      setGraphMapRevision: vi.fn(),
      // A finished scan also has File links read the open file's links again.
      relationshipsGenerationRef: { current: 0 },
      setRelationshipsMembership: vi.fn(),
      setFootprintRevision: vi.fn(),
      yieldToUi: async () => undefined,
      refreshSideData: vi.fn(async () => undefined),
      window: { setTimeout: vi.fn() },
      primaryView: "project",
      rightPaneView: "inspector",
      dashboardAutoLoadAttemptedRef: { current: false },
      loadDashboardData: vi.fn(),
      selectedProjectId: 21,
      loadProjectData: vi.fn()
    });
    const candidate = { path: "C:\\QA\\notes-app", displayName: "notes-app", alreadyRegistered: false, overlapKind: "none" };
    return { add: () => add(candidate), refreshAfterScanFinish, liteRead, api, projects: () => projects };
  }

  it("shows the finished scan's numbers when the read from the add finishes last", async () => {
    const h = addThenFinishHarness();
    const adding = h.add();
    await vi.waitFor(() => expect(h.api.projectsListLite).toHaveBeenCalledOnce());
    // The small folder is scanned before the add's own read comes back.
    await h.refreshAfterScanFinish();
    expect(h.projects()[0]).toMatchObject({ scanState: "scanned", contextCount: 4 });
    // The add's read was taken while the scan still ran.
    h.liteRead.resolve([project({ scanState: "outdated", contextCount: 0 })]);
    await adding;
    expect(h.projects()).toHaveLength(1);
    expect(h.projects()[0]).toMatchObject({ scanState: "scanned", contextCount: 4 });
  });

  it("still shows the add's list at once when it comes back first", async () => {
    const h = addThenFinishHarness();
    const adding = h.add();
    await vi.waitFor(() => expect(h.api.projectsListLite).toHaveBeenCalledOnce());
    h.liteRead.resolve([project({ scanState: "outdated", contextCount: 0 })]);
    await adding;
    expect(h.projects()[0]).toMatchObject({ scanState: "outdated" });
    await h.refreshAfterScanFinish();
    expect(h.projects()[0]).toMatchObject({ scanState: "scanned", contextCount: 4 });
  });

  it("is the refresh the scan poll runs when a scan ends", () => {
    const poll = app.slice(app.indexOf("const statuses = await Promise.all(runningJobIds.map((jobId) => api.scanStatus(jobId)));"));
    const finishedBranch = poll.slice(poll.indexOf("if (finished) {"), poll.indexOf("schedule(document.hidden ? 2_000 : 500);"));
    expect(finishedBranch).toContain("await refreshAfterScanFinish();");
    expect(finishedBranch).toContain("void refreshWatcherStatus();");
  });

  it("guards every add path's list read the same way", () => {
    for (const [name, next] of [
      ["addDiscoveryCandidateAsRoot", "addVisibleDiscoveryCandidatesAsRoots"],
      ["addVisibleDiscoveryCandidatesAsRoots", "runOrphanSearch"],
      ["autoRegisterStrongCandidates", "runGlobalDeepScan"],
      ["addShellViewerToProjects", "continueSubtreeScan"]
    ]) {
      const start = app.indexOf(`const ${name} = useCallback`);
      const body = app.slice(start, app.indexOf(`const ${next} = useCallback`, start));
      expect(body, name).toContain("projectListOrderRef.current.issue()");
      expect(body, name).toContain("projectListOrderRef.current.accept(listTicket)");
    }
  });
});

describe("a file Code Hangar saves shows its new size", () => {
  const row = (id: number, nodeId: number, bytes: number, parentNavId: number | null = null): NavItem => ({
    id, nodeId, parentNavId, path: `item-${id}`, displayName: `item-${id}`, itemKind: nodeId === 90 ? "file" : "directory",
    aggregateApparentBytes: bytes, children: []
  } as unknown as NavItem);

  function loaded() {
    let state = projectWorkspaceReducer(initialProjectWorkspaceState, { type: "begin", projectId: 4, generation: 1 });
    state = projectWorkspaceReducer(state, {
      type: "root-success", projectId: 4, generation: 1, resetExpansion: true,
      rootPage: { items: [row(1, 10, 391), row(2, 20, 50)], total: 2, hasMore: false, nextOffset: 2, loaded: true }
    });
    return projectWorkspaceReducer(state, {
      type: "tree-page", key: "1", append: false,
      page: { items: [row(3, 90, 91, 1)], total: 1, hasMore: false, nextOffset: 1, loaded: true }
    });
  }

  it("updates the saved file's row and its folder, and opens nothing", () => {
    const before = loaded();
    const after = projectWorkspaceReducer(before, {
      type: "refresh-rows", projectId: 4, generation: 1, items: [row(1, 10, 500), row(3, 90, 200, 1)]
    });
    expect(after.treePages.root.items.map((item) => item.aggregateApparentBytes)).toEqual([500, 50]);
    expect(after.treePages["1"].items[0].aggregateApparentBytes).toBe(200);
    expect(after.expandedTree).toBe(before.expandedTree);
    expect(Object.keys(after.treePages)).toEqual(Object.keys(before.treePages));
  });

  it("ignores rows from a project that is no longer open", () => {
    const before = loaded();
    expect(projectWorkspaceReducer(before, { type: "refresh-rows", projectId: 5, generation: 1, items: [row(1, 10, 500)] })).toBe(before);
    expect(projectWorkspaceReducer(before, { type: "refresh-rows", projectId: 4, generation: 0, items: [row(1, 10, 500)] })).toBe(before);
  });

  it("Save and Undo re-read the file's rows after the write", async () => {
    const refreshWrittenFile = vi.fn(async () => undefined);
    const common = {
      changesUnlocked: true,
      beginFileWrite: () => () => undefined,
      dispatchFileDraft: vi.fn(),
      setEditUndo: vi.fn(),
      setPreview: vi.fn(),
      invalidatePreviewCache: vi.fn(),
      refreshWrittenFile,
      setStatusText: vi.fn(),
      setEditSaving: vi.fn()
    };
    const save = appCallback<(hash: string) => Promise<boolean>>("saveEditedFile", "discardTextDraft", {
      ...common,
      preview: { nodeId: 9, projectId: 4, displayName: "README.md", source: "old" },
      activeDraft: { baseline: "old", text: "new text" },
      activeDraftKey: "4:9",
      editDraft: "new text",
      api: { writeFileContent: vi.fn(async () => "old") }
    });
    await expect(save("hash")).resolves.toBe(true);
    expect(refreshWrittenFile).toHaveBeenCalledExactlyOnceWith(4, 9);

    refreshWrittenFile.mockClear();
    const undo = appCallback<() => Promise<void>>("undoEditedFile", "openRewrite", {
      ...common,
      editUndo: { nodeId: 9, projectId: 4, previous: "old", applied: "new text" },
      requestConfirm: vi.fn(async () => true),
      fileDraftKey: (projectId: number, nodeId: number) => `${projectId}:${nodeId}`,
      api: { writeFileContent: vi.fn(async () => "new text") }
    });
    await undo();
    expect(refreshWrittenFile).toHaveBeenCalledExactlyOnceWith(4, 9);
  });

  it("Details takes the size from the file's fresh row", async () => {
    let preview = { nodeId: 9, projectId: 4, sizeBytes: 91 };
    const other = { nodeId: 8, projectId: 4, sizeBytes: 12 };
    const refresh = appCallback<(projectId: number, nodeId: number) => Promise<void>>("refreshWrittenFile", "saveEditedFile", {
      refreshProjectNodeRows: vi.fn(async () => ({ id: 3, nodeId: 9, aggregateApparentBytes: 97 })),
      setPreview: (update: (value: typeof preview) => typeof preview) => { preview = update(preview); }
    });
    await refresh(4, 9);
    expect(preview.sizeBytes).toBe(97);
    let unrelated = other;
    const refreshOther = appCallback<(projectId: number, nodeId: number) => Promise<void>>("refreshWrittenFile", "saveEditedFile", {
      refreshProjectNodeRows: vi.fn(async () => ({ id: 3, nodeId: 9, aggregateApparentBytes: 97 })),
      setPreview: (update: (value: typeof other) => typeof other) => { unrelated = update(unrelated); }
    });
    await refreshOther(4, 9);
    expect(unrelated.sizeBytes).toBe(12);
  });

  it("the changed rows come from the list the save itself updated", () => {
    const rust = readFileSync(new URL("../../../../crates/hangar-api/src/edit_snapshot.rs", import.meta.url), "utf8") as string;
    const write = rust.slice(rust.indexOf("fn snapshot_and_write_with_conn("), rust.indexOf("fn build_in_app_change_set("));
    expect(write.indexOf("hangar_db::refresh_file_after_in_app_write(")).toBeGreaterThan(write.indexOf("let replaced = match path_link_count(target)"));
  });
});

describe("a finished scan says what its numbers count", () => {
  const finished = (overrides: Partial<ScanStatus> = {}): ScanStatus => ({
    jobId: "scan-1", state: "completed", scanPhase: "completed", scannedFiles: 8, indexedDocuments: 4,
    startedAtMs: 1_000, updatedAtMs: 1_400, estimatedTotalFiles: 8, estimatedTotalBytes: 280, partial: false,
    rootIds: [7], rootPaths: ["C:\\QA\\notes-app"], currentPath: null, error: null, message: "Scan finished.", ...overrides
  } as ScanStatus);

  it("counts files and folders, and never says so far", () => {
    const parts = scanProgressParts(finished());
    expect(parts.countText).toBe("8 files and folders · 280 B read");
    expect(parts.timeText).toBe("took under a second");
    expect(parts.detailText).not.toContain("so far");
  });

  it("says how long a longer or stopped scan ran", () => {
    expect(scanProgressParts(finished({ updatedAtMs: 13_000 })).timeText).toBe("took 12s");
    const stopped = scanProgressParts(finished({ state: "cancelled", scanPhase: "cancelled", updatedAtMs: 13_000 }));
    expect(stopped.timeText).toBe("stopped after 12s");
    expect(stopped.detailText).not.toContain("so far");
  });

  it("keeps so far for a scan that is still running", () => {
    const running = scanProgressParts(finished({ state: "running", scanPhase: "scanning", estimatedTotalFiles: null, updatedAtMs: Date.now(), startedAtMs: Date.now() - 5_000 }));
    expect(running.timeText).toMatch(/so far$/);
  });

  it("explains why the size can be smaller than the folder", () => {
    expect(SCAN_TOTALS_HELP).toContain("every file and folder");
    expect(SCAN_TOTALS_HELP).toMatch(/dist or node_modules/);
    const settings = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;
    expect(settings).toContain('data-help={status.state === "completed" ? SCAN_TOTALS_HELP');
  });
});
