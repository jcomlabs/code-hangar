// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ts from "typescript";
import { afterEach, describe, expect, it, vi } from "vitest";
import { initialProjectWorkspaceState, projectWorkspaceReducer, type ProjectWorkspaceAction, type ProjectWorkspaceState, type useProjectWorkspace } from "../useProjectWorkspace";
import { nextTreeFolderToLoad, ProjectFileTree, visibleTreeItems } from "../views/project-center/FileTree";
import { appendFileHistoryEntry, INITIAL_WORKSPACE_ROUTE, workspaceRouteStatusText, type FileHistoryEntry } from "../workspaceRoute";
import type { NavItem } from "../types";

const app = ts.createSourceFile("App.tsx", readFileSync(new URL("../App.tsx", import.meta.url), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
afterEach(() => vi.useRealTimers());

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { resolve, reject, promise };
}

function callback<T>(name: string, bindings: Record<string, unknown>): T {
  let initializer: ts.Expression | undefined;
  const visit = (node: ts.Node) => {
    if (ts.isVariableDeclaration(node) && node.name.getText(app) === name) initializer = node.initializer;
    ts.forEachChild(node, visit);
  };
  visit(app);
  if (!initializer) throw new Error(`Missing actual App callback ${name}`);
  const { outputText } = ts.transpileModule(`const result = ${initializer.getText(app)};`, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
  });
  return new Function(...Object.keys(bindings), "useCallback", `${outputText}; return result;`)(
    ...Object.values(bindings), (fn: unknown) => fn
  ) as T;
}

function item(id: number, name: string, directory = false, parentNavId: number | null = null): NavItem {
  return {
    id, nodeId: id, projectId: 7, parentNavId, path: name, displayPath: name, displayName: name,
    itemKind: directory ? "directory" : "file", priority: 0, isContext: false, isMarkdown: !directory,
    isSensitive: false, protectedLevel: null, childCount: directory ? 500 : 0, fullyScanned: true,
    collapseDefault: false, scanError: null, aggregateApparentBytes: null, aggregateAllocatedBytes: null,
    aggregatePhysicalBytes: null, aggregateBytesPartial: false, cloudOnly: false, children: []
  };
}

const folder = item(10, "docs", true);
const first = item(11, "first.md", false, 10);
const selected = item(230, "file230.md", false, 10);

function ready(): ProjectWorkspaceState {
  return {
    ...initialProjectWorkspaceState, activeProjectId: 7, generation: 1, loadStatus: "ready",
    treePages: {
      root: { items: [folder], total: 1, hasMore: false, nextOffset: 1 },
      "10": { items: [first], total: 500, hasMore: true, nextOffset: 200 }
    }, expandedTree: new Set([10])
  };
}

function treeHtml(state: ProjectWorkspaceState) {
  return renderToStaticMarkup(createElement(ProjectFileTree, {
    rootTreeItems: state.treePages.root.items, activeNodeId: selected.nodeId ?? null,
    expandedTree: state.expandedTree, treePages: state.treePages, treeLoading: state.treeLoading,
    toggleExpandedTree: vi.fn(), loadTreeChildren: vi.fn(), continueSubtreeScan: vi.fn(),
    explainFolder: vi.fn(), showTreeMenu: vi.fn(), showProtectedMetadata: false, openNode: vi.fn()
  }));
}

function clickActualFolderRetry(state: ProjectWorkspaceState, onLoadMore: (id: number, offset: number) => unknown) {
  const source = ts.createSourceFile("FileTree.tsx", readFileSync(new URL("../views/project-center/FileTree.tsx", import.meta.url), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  let handler: ts.Expression | undefined;
  const visit = (node: ts.Node) => {
    if (ts.isJsxElement(node) && node.openingElement.tagName.getText(source) === "button"
      && node.children.some((child) => child.getText(source).includes('"Retry folder"'))) {
      const click = node.openingElement.attributes.properties.find((attribute): attribute is ts.JsxAttribute => ts.isJsxAttribute(attribute) && attribute.name.getText(source) === "onClick");
      if (click?.initializer && ts.isJsxExpression(click.initializer)) handler = click.initializer.expression;
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  if (!handler) throw new Error("Actual folder retry handler not found");
  const bindings = {
    keyboard: null, visibleTreeItems, childItems: state.treePages["10"].items,
    showFolders: true, showFiles: true, sort: { key: "default", dir: "asc" }, filterKeep: null,
    item: folder, pages: state.treePages, onLoadMore
  };
  const output = ts.transpileModule(`const click = ${handler.getText(source)};`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
  new Function(...Object.keys(bindings), `${output}; click();`)(...Object.values(bindings));
}

describe("actual lazy tree lifecycle", () => {
  it("does not call an invalidated expanded folder empty after scan refresh", () => {
    const loading = projectWorkspaceReducer(ready(), { type: "load-start", generation: 2 });
    const refreshed = projectWorkspaceReducer(loading, {
      type: "root-success", projectId: 7, generation: 2,
      rootPage: { items: [folder], total: 1, hasMore: false, nextOffset: 1 }, resetExpansion: false
    });
    expect(refreshed.treePages["10"]).toBeUndefined(); // stale scan rows must not survive
    expect(refreshed.expandedTree.has(10)).toBe(true);
    expect(treeHtml(refreshed)).not.toContain("Empty folder");
  });

  it("retains a newly revealed selection when an older first page completes", () => {
    const before = ready();
    delete before.treePages["10"];
    const revealed = projectWorkspaceReducer(before, {
      type: "reveal-path", projectId: 7, generation: 1, path: [folder, selected]
    });
    const paged = projectWorkspaceReducer(revealed, {
      type: "tree-page", key: "10", append: false,
      page: { items: [first], total: 500, hasMore: true, nextOffset: 200 }
    });
    expect(paged.treePages["10"].items.map((entry) => entry.id)).toContain(230);
    expect(paged.treePages["10"].nextOffset).toBe(200);
    expect(paged.treePages["10"].hasMore).toBe(true);
  });

  it("keeps page offsets independent of reveal injection and deduplicates subsequent pages", () => {
    const revealed = projectWorkspaceReducer(ready(), {
      type: "reveal-path", projectId: 7, generation: 1, path: [folder, selected]
    });
    expect(revealed.treePages["10"].nextOffset).toBe(200);
    const complete = projectWorkspaceReducer(revealed, {
      type: "tree-page", key: "10", append: true,
      page: { items: [selected], total: 500, hasMore: false, nextOffset: 500 }
    });
    expect(complete.treePages["10"].items.filter((entry) => entry.id === selected.id)).toHaveLength(1);
    expect(complete.treePages["10"].nextOffset).toBe(500);
    expect(complete.treePages["10"].hasMore).toBe(false);
  });

  it("schedules only one visible expanded first page, never closed folders or load-more pages", () => {
    const rows = [10, 20, 30].map((id) => ({ id, nodeId: id, parentId: null, directory: true, expanded: id !== 30 }));
    expect(nextTreeFolderToLoad(rows, {}, new Set(), false)).toBe(10);
    expect(nextTreeFolderToLoad(rows, {}, new Set(["10"]), false)).toBeNull();
    expect(nextTreeFolderToLoad(rows, ready().treePages, new Set(), false)).toBe(20);
    const pages = { ...ready().treePages, "20": { items: [], total: 0, hasMore: false, loaded: false, error: "read failed" } };
    expect(nextTreeFolderToLoad(rows, pages, new Set(), false)).toBeNull();
    expect(nextTreeFolderToLoad(rows, {}, new Set(), true)).toBeNull();
  });

  it("renders explicit retry for a failed folder read, keeping already loaded rows", () => {
    const failed = projectWorkspaceReducer(ready(), { type: "tree-error", key: "10", error: "Inventory busy" });
    const html = treeHtml(failed);
    expect(html).toContain("Inventory busy");
    expect(html).toContain("Retry folder");
    expect(html).toContain("first.md");
    expect(html).not.toContain("Empty folder");
    expect(failed.treePages["10"].nextOffset).toBe(200);
  });

  it("exposes root retry without erasing the loaded root rows", () => {
    const failed = projectWorkspaceReducer(ready(), { type: "tree-error", key: "root", error: "Root page busy" });
    const html = treeHtml(failed);
    expect(html).toContain("Retry the list");
    expect(html).toContain("Root page busy");
    expect(html).toContain('aria-label="docs"');
    expect(failed.treePages.root.nextOffset).toBe(1);
  });
});

function historyHarness(direction: "back" | "forward") {
  const a = { nodeId: 1, projectId: 7 };
  const b = { nodeId: 2, projectId: 7 };
  const state = { back: direction === "back" ? [a] : [] as FileHistoryEntry[], forward: direction === "forward" ? [a] : [] as FileHistoryEntry[] };
  const sequence = { current: 0 };
  const bindings = {
    shellViewerRef: { current: null }, selectionSeq: sequence, historyNavigationSeq: { current: 0 },
    viewBackStack: [], viewForwardStack: [], backStack: state.back, forwardStack: state.forward, preview: b,
    currentWorkspaceRoute: vi.fn(), applyWorkspaceRoute: vi.fn(), openNodeInTree: vi.fn(),
    setViewBackStack: vi.fn(), setViewForwardStack: vi.fn(),
    setBackStack: (update: (stack: FileHistoryEntry[]) => FileHistoryEntry[]) => { state.back = update(state.back); },
    setForwardStack: (update: (stack: FileHistoryEntry[]) => FileHistoryEntry[]) => { state.forward = update(state.forward); },
    appendFileHistoryEntry,
    openNode: vi.fn(async () => { sequence.current += 1; return false; })
  };
  return { a, b, state, bindings, run: callback<() => Promise<void>>(direction === "back" ? "goBack" : "goForward", bindings) };
}

describe("actual file history callbacks", () => {
  it.each(["back", "forward"] as const)("does not consume %s history when opening fails", async (direction) => {
    const h = historyHarness(direction);
    const before = { back: [...h.state.back], forward: [...h.state.forward] };
    await h.run();
    expect(h.state).toEqual(before);
  });

  it.each(["back", "forward"] as const)("commits %s only after success", async (direction) => {
    const h = historyHarness(direction);
    const pending = deferred<boolean>();
    h.bindings.openNode.mockImplementation(() => { h.bindings.selectionSeq.current += 1; return pending.promise; });
    const run = h.run();
    expect(h.state[direction]).toEqual([h.a]);
    pending.resolve(true);
    await run;
    expect(h.state[direction]).toEqual([]);
    expect(h.state[direction === "back" ? "forward" : "back"]).toEqual([h.b]);
  });

  it.each(["back", "forward"] as const)("does not commit %s after a project or navigation intent supersedes it", async (direction) => {
    for (const scope of ["selectionSeq", "historyNavigationSeq"] as const) {
      const h = historyHarness(direction);
      const pending = deferred<boolean>();
      h.bindings.openNode.mockImplementation(() => { h.bindings.selectionSeq.current += 1; return pending.promise; });
      const before = { back: [...h.state.back], forward: [...h.state.forward] };
      const run = h.run();
      h.bindings[scope].current += 1;
      pending.resolve(true); // Even a completed open cannot commit obsolete history.
      await run;
      expect(h.state).toEqual(before);
    }
  });

  it.each(["back", "forward"] as const)("deduplicates a double %s before the first request finishes", async (direction) => {
    const h = historyHarness(direction);
    const requests = [deferred<boolean>(), deferred<boolean>()];
    let next = 0;
    h.bindings.openNode.mockImplementation(() => { h.bindings.selectionSeq.current += 1; return requests[next++].promise; });
    const firstRun = h.run();
    const secondRun = h.run();
    requests[1].resolve(true);
    await secondRun;
    requests[0].resolve(true);
    await firstRun;
    expect(h.state[direction]).toEqual([]);
    expect(h.state[direction === "back" ? "forward" : "back"]).toEqual([h.b]);
  });

  it.each(["showSettings", "applyWorkspaceRoute"] as const)("a pending Back cannot reopen its file after actual %s navigation", async (navigation) => {
    const h = historyHarness("back");
    const pending = deferred<{ nodeId: number; projectId: number }>();
    const setPreview = vi.fn();
    const setPrimaryView = vi.fn();
    const setProjectView = vi.fn();
    const setStatusText = vi.fn();
    const bindings: Record<string, unknown> = {
      ...h.bindings, setPreview, setPrimaryView, setProjectView, setStatusText,
      previewMode: "rendered", previewPolicy: {}, previewCacheRef: { current: new Map() },
      selectedProjectId: 7, historyFileNodeId: undefined, beginProject: vi.fn(), planJobId: null,
      shellOpenIntentGenerationRef: { current: 0 }, shellOpenChoiceResolverRef: { current: null }, setShellOpenChoice: vi.fn(),
      setPreviewSession: vi.fn(), setRelationships: vi.fn(), setRelationshipsMembership: vi.fn(),
      setRelationshipsLoading: vi.fn(), setFileOrphanLoading: vi.fn(),
      setProjectSidebarFocus: vi.fn(), setDiscoverView: vi.fn(), setOrphanMode: vi.fn(),
      setSettingsView: vi.fn(), setRightPaneView: vi.fn(), prepareDiscoverScope: vi.fn(),
      pushWorkspaceRoute: vi.fn(), workspaceRouteStatusText, applyDocumentOpenLayout: vi.fn(),
      yieldToUi: () => Promise.resolve(), api: { filePreview: vi.fn(() => pending.promise) }
    };
    bindings.invalidateShellOpenIntent = callback("invalidateShellOpenIntent", bindings);
    bindings.openNode = callback("openNode", bindings);
    const run = callback<() => Promise<void>>("goBack", bindings)();
    await Promise.resolve(); // openNode has genuinely reached the deferred preview read.
    expect((bindings.api as { filePreview: ReturnType<typeof vi.fn> }).filePreview).toHaveBeenCalledOnce();
    if (navigation === "showSettings") callback<(view: string) => void>(navigation, bindings)("appearance");
    else callback<(route: unknown) => void>(navigation, bindings)({ ...INITIAL_WORKSPACE_ROUTE, primaryView: "settings", selectedProjectId: 7 });
    expect(setPrimaryView).toHaveBeenLastCalledWith("settings");
    const statusCount = setStatusText.mock.calls.length;
    const routeCount = setProjectView.mock.calls.length;
    pending.resolve(h.a);
    await run;
    expect(setPreview).not.toHaveBeenCalled();
    expect(setPrimaryView).toHaveBeenCalledTimes(1);
    expect(setProjectView).toHaveBeenCalledTimes(routeCount);
    expect(setStatusText).toHaveBeenCalledTimes(statusCount);
    expect(h.state).toEqual({ back: [h.a], forward: [] });
  });
});

// Run the actual hook with an in-memory reducer and refs: only React scheduling
// and IPC are substituted, never its request/epoch/timeout implementation.
function workspaceHarness() {
  const source = ts.createSourceFile("useProjectWorkspace.ts", readFileSync(new URL("../useProjectWorkspace.ts", import.meta.url), "utf8"), ts.ScriptTarget.Latest, true);
  const declaration = source.statements.find((node): node is ts.FunctionDeclaration => ts.isFunctionDeclaration(node) && node.name?.text === "useProjectWorkspace");
  if (!declaration) throw new Error("Actual workspace hook not found");
  const text = declaration.getText(source).replace(/^export\s+/, "");
  const output = ts.transpileModule(text, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
  let state = initialProjectWorkspaceState;
  const calls: Array<{ projectId: number; parent: number | null; limit: number; offset: number; pending: ReturnType<typeof deferred<{ items: NavItem[]; total: number; hasMore: boolean }>> }> = [];
  const api = {
    projectNavChildren: vi.fn((projectId: number, parent: number | null, limit: number, offset: number) => {
      const pending = deferred<{ items: NavItem[]; total: number; hasMore: boolean }>();
      calls.push({ projectId, parent, limit, offset, pending });
      return pending.promise;
    })
  };
  const bindings = {
    api, PROJECT_LOAD_TIMEOUT_MS: 30000, initialProjectWorkspaceState, projectWorkspaceReducer,
    useReducer: () => [state, (action: ProjectWorkspaceAction) => { state = projectWorkspaceReducer(state, action); }],
    useRef: (value: unknown) => ({ current: value }), useCallback: (fn: unknown) => fn
  };
  const hook = new Function(...Object.keys(bindings), `${output}; return useProjectWorkspace();`)(...Object.values(bindings)) as ReturnType<typeof useProjectWorkspace>;
  hook.beginProject(7);
  return { hook, calls, api, dispatch: (action: ProjectWorkspaceAction) => { state = projectWorkspaceReducer(state, action); }, get state() { return state; } };
}

describe("actual lazy request lifecycle", () => {
  it("deduplicates concurrent folder loads and retries a failure at the same native offset", async () => {
    const h = workspaceHarness();
    h.dispatch({ type: "tree-page", key: "10", page: ready().treePages["10"], append: false });
    const firstRun = h.hook.loadTreeChildren(7, 10, { append: true, offset: 200 });
    const duplicate = h.hook.loadTreeChildren(7, 10, { append: true, offset: 200 });
    expect(duplicate).toBe(firstRun);
    await Promise.resolve();
    expect(h.calls).toHaveLength(1);
    expect(h.calls[0]).toMatchObject({ projectId: 7, parent: 10, limit: 200, offset: 200 });
    h.calls[0].pending.reject(new Error("Inventory busy"));
    expect(await firstRun).toBe("Inventory busy");
    expect(h.state.treeLoading.size).toBe(0);
    expect(h.state.treePages["10"].error).toBe("Inventory busy");
    expect(h.state.treePages["10"].nextOffset).toBe(200);
    let retry!: Promise<string | null>;
    clickActualFolderRetry(h.state, (id, offset) => { retry = h.hook.loadTreeChildren(7, id, { append: true, offset }); });
    await Promise.resolve();
    h.calls[1].pending.resolve({ items: [selected], total: 201, hasMore: false });
    await retry;
    expect(h.calls[1].offset).toBe(200);
    expect(h.state.treePages["10"].nextOffset).toBe(201);
    expect(h.state.treePages["10"].error).toBeUndefined();
  });

  it.each(["resolve", "reject"] as const)("ignores late %s and finally across project A to B to A", async (outcome) => {
    const h = workspaceHarness();
    const old = h.hook.loadTreeChildren(7, 10);
    await Promise.resolve();
    h.hook.beginProject(8);
    h.hook.beginProject(7);
    const current = h.hook.loadTreeChildren(7, 10);
    await Promise.resolve();
    if (outcome === "resolve") h.calls[0].pending.resolve({ items: [first], total: 1, hasMore: false });
    else h.calls[0].pending.reject(new Error("Obsolete failure"));
    expect(await old).toBeNull();
    expect(h.state.treeLoading.has("10")).toBe(true);
    expect(h.state.treePages["10"]).toBeUndefined();
    h.calls[1].pending.resolve({ items: [selected], total: 1, hasMore: false });
    await current;
    expect(h.state.treePages["10"].items).toEqual([selected]);
  });

  it("turns a stalled read into retryable failure and ignores its later response", async () => {
    vi.useFakeTimers();
    const h = workspaceHarness();
    const old = h.hook.loadTreeChildren(7, 10);
    await Promise.resolve();
    await vi.advanceTimersByTimeAsync(30000);
    expect(await old).toContain("timed out");
    expect(h.state.treeLoading.size).toBe(0);
    const retry = h.hook.loadTreeChildren(7, 10);
    await Promise.resolve();
    h.calls[1].pending.resolve({ items: [selected], total: 1, hasMore: false });
    await retry;
    h.calls[0].pending.resolve({ items: [first], total: 1, hasMore: false });
    await Promise.resolve();
    expect(h.state.treePages["10"].items).toEqual([selected]);
  });
});
