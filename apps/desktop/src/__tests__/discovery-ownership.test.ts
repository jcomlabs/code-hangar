// @ts-expect-error Node is used only by Vitest.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import { codeFilesNotReadNote, documentSearchCriteriaKey } from "../documentSearch";
import { appendSearchHits } from "../liveSearchResults";

const source = ts.createSourceFile("App.tsx", readFileSync(new URL("../App.tsx", import.meta.url), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
function callback(name: string, bindings: Record<string, unknown>): (...args: unknown[]) => Promise<void> {
  let found: ts.ArrowFunction | undefined;
  const visit = (node: ts.Node) => {
    if (ts.isVariableDeclaration(node) && node.name.getText(source) === name && node.initializer && ts.isCallExpression(node.initializer)) {
      const first = node.initializer.arguments[0];
      if (first && ts.isArrowFunction(first)) found = first;
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  if (!found) throw new Error(`Missing callback ${name}`);
  // A module loaded on demand comes from the test's `loadModule`.
  const js = ts.transpileModule(`const run = ${found.getText(source)};`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText
    .replace(/\bimport\(/g, "loadModule(");
  return new Function(...Object.keys(bindings), `${js}; return run;`)(...Object.values(bindings));
}

describe("discovery result ownership", () => {
  it("keeps foreground results when an earlier background shell refresh completes late", async () => {
    let finishBackground!: (value: unknown) => void;
    const background = new Promise(resolve => { finishBackground = resolve; });
    const globalReport = { sessions: ["global session"], totalCandidates: 117, totalSessions: 1 };
    const selectedReport = { sessions: [], totalCandidates: 0, totalSessions: 0 };
    let calls = 0;
    let visible: unknown;
    let sessions: unknown;
    const noop = () => {};
    const bindings = {
      discoveryHasUserRequestRef: { current: false },
      api: { projectDiscoveryReport: () => ++calls === 1 ? background : Promise.resolve(selectedReport) },
      setProjectDiscoveryReport: (value: unknown) => { visible = value; },
      setSessionInventory: (value: unknown) => { sessions = value; },
      setSessionInventoryRefreshing: noop, setSessionInventoryError: noop,
      setSessionInventoryState: noop, sessionInventoryReportState: () => "fresh",
      setProjectDiscoveryLoading: noop, setProjectDiscoveryError: noop,
      setStatusText: noop, yieldToUi: () => Promise.resolve()
    };
    const refresh = callback("refreshShellProjectDiscovery", bindings)();
    await callback("runProjectDiscovery", bindings)(500, "projects");
    finishBackground(globalReport);
    await refresh;
    expect(visible).toBe(selectedReport);
    expect(sessions).toBe(globalReport.sessions);
  });

  it("allows background discovery to hydrate before a user search", async () => {
    const report = { sessions: [], totalCandidates: 1 };
    let visible: unknown;
    const noop = () => {};
    await callback("refreshShellProjectDiscovery", {
      discoveryHasUserRequestRef: { current: false },
      api: { projectDiscoveryReport: async () => report },
      setProjectDiscoveryReport: (value: unknown) => { visible = value; },
      setSessionInventory: noop, setSessionInventoryRefreshing: noop,
      setSessionInventoryError: noop, setSessionInventoryState: noop,
      sessionInventoryReportState: () => "fresh"
    })();
    expect(visible).toBe(report);
  });
});

describe("search feedback and file opening after navigation", () => {
  it.each([true, false])("only reports a delayed search failure to the matching form (still visible: %s)", async (visible) => {
    const keep = () => {};
    const setStatusText = vi.fn();
    const filters = { query: "example", scope: "current" as const, projectId: 1, indexedKind: "context", pathFilter: "", nameFilter: "", limit: 10, includeFixtureProjects: true };
    const visibleDocumentSearchCriteriaRef = { current: documentSearchCriteriaKey(filters) };
    let fail!: (reason: Error) => void;
    const result = new Promise((_resolve, reject) => { fail = reject; });
    const searchDocuments = vi.fn(() => result);
    const run = callback("runDocumentSearch", {
      api: { searchDocuments }, documentSearchSeq: { current: 0 }, deepSearchJob: { current: null },
      visibleDocumentSearchCriteriaRef, documentSearchCriteriaKey,
      documentScope: filters.scope, selectedProjectId: 1, currentDocumentProjectAvailable: true,
      documentQuery: filters.query, documentKind: filters.indexedKind, documentNameFilter: "", documentPathFilter: "",
      documentLimit: 10, demosVisible: true, documentSearchLevel: "docs", deepSearchIncludeGenerated: false,
      documentIncludeCode: false, codeSearching: false, performanceMode: "balanced",
      setCodeSearchNote: keep, setCodeSearchTruncated: keep, setCodeSearching: keep,
      setDeepSearching: keep, setDeepSearchStatus: keep, setDeepSearchNote: keep,
      setDocumentHits: keep, setDocumentSearchTruncated: keep, setDocumentSearchDuration: keep,
      setDocumentSearchError: keep, setDocumentSearching: keep, setDocumentSearchRan: keep,
      setDocumentSearchCriteria: keep, setStatusText, yieldToUi: () => Promise.resolve(),
      backendErrorLine: (error: Error) => error.message
    });
    const pending = run();
    await Promise.resolve();
    expect(searchDocuments).toHaveBeenCalledOnce();
    if (!visible) visibleDocumentSearchCriteriaRef.current = documentSearchCriteriaKey({ ...filters, projectId: 3 });
    fail(new Error("The original project's index is busy."));
    await pending;
    expect(setStatusText.mock.calls.flat().includes("The original project's index is busy.")).toBe(visible);
  });

  it.each([
    ["cut short with nothing found", true, 0, "Code Hangar didn't get to every code file. Search one project, or add a folder under More filters."],
    ["cut short with a full list", true, 2, "Showing the first 2 search results."],
    ["complete", false, 1, "Search inside files found 1 code file too."]
  ])("the status line of a code search %s", async (_case, truncated, found, line) => {
    const keep = () => {};
    const setStatusText = vi.fn();
    const criteria = { query: "example", scope: "all" as const, projectId: null, indexedKind: "context", pathFilter: "", nameFilter: "", limit: 2, includeFixtureProjects: true, level: "code" as const };
    await callback("runDocumentSearch", {
      api: {
        searchDocuments: async () => ({ hits: [], truncated: false, durationMs: 1 }),
        searchCode: async () => ({ hits: Array.from({ length: found }, (_, index) => ({ nodeId: index, projectId: 1, title: "a.rs", path: `${index}/a.rs`, snippet: "" })), truncated, durationMs: 1 })
      },
      loadModule: async () => ({ appendSearchHits }), codeFilesNotReadNote,
      documentSearchSeq: { current: 0 }, deepSearchJob: { current: null },
      visibleDocumentSearchCriteriaRef: { current: documentSearchCriteriaKey(criteria) }, documentSearchCriteriaKey,
      documentScope: "all", selectedProjectId: null, currentDocumentProjectAvailable: false,
      documentQuery: criteria.query, documentKind: criteria.indexedKind, documentNameFilter: "", documentPathFilter: "",
      documentLimit: criteria.limit, demosVisible: true, documentSearchLevel: "code", deepSearchIncludeGenerated: false,
      documentIncludeCode: true, codeSearching: false, performanceMode: "balanced",
      setCodeSearchNote: keep, setCodeSearchTruncated: keep, setCodeSearching: keep,
      setDeepSearching: keep, setDeepSearchStatus: keep, setDeepSearchNote: keep,
      setDocumentHits: keep, setDocumentSearchTruncated: keep, setDocumentSearchDuration: keep,
      setDocumentSearchError: keep, setDocumentSearching: keep, setDocumentSearchRan: keep,
      setDocumentSearchCriteria: keep, setStatusText, yieldToUi: () => Promise.resolve(),
      backendErrorLine: (error: Error) => error.message
    })();
    expect(setStatusText).toHaveBeenLastCalledWith(line);
  });

  it("keeps Back in control when the abandoned result fails to open", async () => {
    const historyNavigationSeq = { current: 1 };
    const setStatusText = vi.fn();
    let fail!: (reason: Error) => void;
    const result = new Promise((_resolve, reject) => { fail = reject; });
    const filePreview = vi.fn(() => result);
    const keep = () => {};
    const open = callback("openNode", {
      historyNavigationSeq, selectionSeq: { current: 1 }, previewMode: "rendered", previewPolicy: {},
      previewCacheRef: { current: new Map() }, api: { filePreview }, setStatusText,
      setPreviewSession: keep, setRelationships: keep, setRelationshipsMembership: keep, setRelationshipsLoading: keep,
      setFileOrphanLoading: keep, yieldToUi: () => Promise.resolve(), backendErrorLine: (error: Error) => error.message
    });
    const pending = open(101, { projectId: 1 });
    await Promise.resolve();
    expect(filePreview).toHaveBeenCalledOnce();
    historyNavigationSeq.current += 1;
    setStatusText("Overview");
    fail(new Error("Abandoned file failed to open"));
    await pending;
    expect(setStatusText).toHaveBeenLastCalledWith("Overview");
  });
});
