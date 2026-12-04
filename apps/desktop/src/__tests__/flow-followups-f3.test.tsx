// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import { fixtureApi } from "../fixtures";
import type { MutationActivityLog, MutationRestorableEntries, MutationStoredEntry, ProjectSummary } from "../types";
import { lostCandidateConfidence } from "../views/DiscoverView";
import {
  countRestoreAllFiles,
  groupRecoveryEntries,
  RecoveryView,
  restoreAllButtonCopy,
  restoreAllScopeForGroup,
  restoreAllTotalKey
} from "../views/RecoveryView";

// Wave-2 follow-ups F3 (the navigation contract "Wave 2 follow-ups").

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const appText = read("../App.tsx");
const recoveryText = read("../views/RecoveryView.tsx");

// Run the real App handlers, not a copy of their logic (same harness as flow-followups-b).
const source = ts.createSourceFile("App.tsx", appText, ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
let appBody: ts.Block | undefined;
const findApp = (node: ts.Node) => {
  if (ts.isFunctionDeclaration(node) && node.name?.text === "App") appBody = node.body;
  ts.forEachChild(node, findApp);
};
findApp(source);
if (!appBody) throw new Error("Missing App");
const body = appBody;

function execute<T>(node: ts.Node, bindings: Record<string, unknown>): T {
  const { outputText } = ts.transpileModule(`const selected = (${node.getText(source)});`, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext, jsx: ts.JsxEmit.React } });
  return new Function(...Object.keys(bindings), `${outputText}\nreturn selected;`)(...Object.values(bindings)) as T;
}

function hookArgument<T>(name: string, bindings: Record<string, unknown>): T {
  const variable = body.statements.filter(ts.isVariableStatement).flatMap((statement) => [...statement.declarationList.declarations])
    .find((item) => ts.isIdentifier(item.name) && item.name.text === name);
  const call = variable?.initializer;
  if (!call || !ts.isCallExpression(call)) throw new Error(`Missing ${name}`);
  return execute(call.arguments[0], bindings);
}

function jsxHandler(attribute: string, marker: string): ts.Expression {
  let found: ts.Expression | undefined;
  const visit = (node: ts.Node) => {
    if (ts.isJsxAttribute(node) && node.name.getText(source) === attribute && node.initializer && ts.isJsxExpression(node.initializer)
      && node.initializer.expression?.getText(source).includes(marker)) found = node.initializer.expression;
    ts.forEachChild(node, visit);
  };
  visit(body);
  if (!found) throw new Error(`Missing ${attribute} handler`);
  return found;
}

function persistenceEffect(): ts.Expression {
  let found: ts.Expression | undefined;
  const visit = (node: ts.Node) => {
    if (ts.isCallExpression(node) && node.expression.getText(source) === "useEffect"
      && node.arguments[0]?.getText(source).includes("PROJECT_STATUS_FILTER_STORAGE_KEY")) found = node.arguments[0];
    ts.forEachChild(node, visit);
  };
  visit(body);
  if (!found) throw new Error("Missing the effect that saves the project list filters");
  return found;
}

describe("Restore all shows the real total on the button", () => {
  const payments = { id: 5, name: "Payments API", path: "C:\\work\\payments", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" } as ProjectSummary;
  const cli = { id: 6, name: "Payments CLI", path: "C:\\work\\payments\\tools\\cli", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" } as ProjectSummary;
  const held = (id: number, originalPath: string, operationId: number | null = 9): MutationStoredEntry => ({ id, operationId, originalPath, storedPath: `H:\\held\\${id}`, spaceRecovered: 0, status: "quarantined" });

  it("names the page's count when the page shows every file, and the counted total otherwise", () => {
    expect(restoreAllButtonCopy({ heldOnPage: 2, label: "Payments API", pageShowsEveryFile: true, countedTotal: 99 }))
      .toEqual({ text: "Restore all 2 files", ariaLabel: "Restore all 2 files from Payments API" });
    expect(restoreAllButtonCopy({ heldOnPage: 2, label: "Payments API", pageShowsEveryFile: false, countedTotal: 57 }))
      .toEqual({ text: "Restore all 57 files", ariaLabel: "Restore all 57 files from Payments API, including 55 on other pages" });
    expect(restoreAllButtonCopy({ heldOnPage: 3, label: "Payments API", pageShowsEveryFile: false, countedTotal: 3 }))
      .toEqual({ text: "Restore all 3 files", ariaLabel: "Restore all 3 files from Payments API" });
    expect(restoreAllButtonCopy({ heldOnPage: 1, label: "Payments API", pageShowsEveryFile: false, countedTotal: 1 }))
      .toEqual({ text: "Restore 1 file", ariaLabel: "Restore 1 file from Payments API" });
  });

  it("shows no number while counting, when the count failed, or when it can't be right", () => {
    const noNumber = { text: "Restore all files", ariaLabel: "Restore all files from Payments API, including those on other pages" };
    // Not counted yet, couldn't be counted (null), nothing found, or fewer than this page already shows.
    expect(restoreAllButtonCopy({ heldOnPage: 2, label: "Payments API", pageShowsEveryFile: false })).toEqual(noNumber);
    expect(restoreAllButtonCopy({ heldOnPage: 2, label: "Payments API", pageShowsEveryFile: false, countedTotal: null })).toEqual(noNumber);
    expect(restoreAllButtonCopy({ heldOnPage: 2, label: "Payments API", pageShowsEveryFile: false, countedTotal: 0 })).toEqual(noNumber);
    expect(restoreAllButtonCopy({ heldOnPage: 4, label: "Payments API", pageShowsEveryFile: false, countedTotal: 3 })).toEqual(noNumber);
  });

  it("counts with the same read-only list and grouping rule Restore all uses", async () => {
    const groups = groupRecoveryEntries([held(1, "C:\\work\\payments\\a.txt")], [payments, cli]);
    const target = restoreAllScopeForGroup(groups[0], [payments, cli]);
    const list = vi.fn(async (): Promise<MutationRestorableEntries> => ({
      // The nested project's file is its own group, so it isn't counted here.
      entries: [held(1, "C:\\work\\payments\\a.txt"), held(2, "C:\\work\\payments\\b.txt"), held(3, "C:\\work\\payments\\tools\\cli\\main.rs")],
      total: 3,
      truncated: false
    }));
    await expect(countRestoreAllFiles(target, list)).resolves.toBe(2);
    expect(list).toHaveBeenCalledTimes(1);
    expect(list).toHaveBeenCalledWith(target.scope);
    // A list cut short, or a failed one, gives no number rather than a wrong one.
    await expect(countRestoreAllFiles(target, async () => ({ entries: [held(1, "C:\\work\\payments\\a.txt")], total: 200_000, truncated: true }))).resolves.toBeNull();
    await expect(countRestoreAllFiles(target, async () => { throw new Error("database is busy"); })).resolves.toBeNull();
  });

  it("keeps a count per group and per scope, so a changed group is counted again", () => {
    const scope = { kind: "folder" as const, root: "C:\\work\\payments", excludeRoots: [] };
    expect(restoreAllTotalKey("project:5", scope)).toBe(restoreAllTotalKey("project:5", { ...scope }));
    expect(restoreAllTotalKey("project:5", scope)).not.toBe(restoreAllTotalKey("project:5", { ...scope, excludeRoots: ["C:\\work\\payments\\tools\\cli"] }));
    expect(restoreAllTotalKey("project:5", scope)).not.toBe(restoreAllTotalKey("project:6", scope));
  });

  it("asks once per group on this page, only when there are more pages, never during a file action, until Recovery refreshes", () => {
    expect(appText).toContain("countRestorableFiles={api.mutationRestorableEntries}");
    expect(recoveryText).toContain("if (!countRestorableFiles || !mutationActivity || pageShowsEveryRestorableFile || !canRestore) return;");
    // Every page's restorable total from the same refresh: when it equals this
    // page's held files, each group's count is already its real total.
    expect(recoveryText).toContain("|| (summary?.heldFilesTotal != null && summary.heldFilesTotal === summary.heldFiles);");
    // The cache belongs to one Recovery list: a refresh brings a new list and new counts.
    expect(recoveryText).toContain("const knownRestoreAllTotals = restoreAllTotals.activity === mutationActivity ? restoreAllTotals.totals : null;");
    expect(recoveryText).toContain("const missing = [...restoreAllTargets.values()].filter((target) => !requested.keys.has(target.key));");
    // The button restores exactly the group it counted.
    expect(recoveryText).toContain("scope: restoreAllTarget.scope,\n                              belongs: restoreAllTarget.belongs");
  });

  it("renders without a number until the count arrives, and never counts a single-page list", () => {
    const list = vi.fn(async (): Promise<MutationRestorableEntries> => ({ entries: [], total: 0, truncated: false }));
    const activity = {
      enabled: true, message: "", operations: [], backups: [],
      storedEntries: [held(11, "C:\\work\\payments\\a.txt"), held(12, "C:\\work\\payments\\b.txt")],
      storedEntriesNextBeforeId: 40
    } as unknown as MutationActivityLog;
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null, mutationActivity: activity,
      mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: null, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [payments], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, runMutationRestoreAll: () => undefined,
      countRestorableFiles: list,
      onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined,
      onHistoryPageChange: () => undefined
    }));
    expect(html).toContain(">Restore all files</button>");
    expect(html).toContain("You see the total before anything starts.");
    // Rendering alone sends nothing; the count runs after the page is shown.
    expect(list).not.toHaveBeenCalled();
  });

  it("shows the real number at once when every page's restorable total is on this page", () => {
    const list = vi.fn(async (): Promise<MutationRestorableEntries> => ({ entries: [], total: 0, truncated: false }));
    // More pages, but the backend's total (same refresh) says both files still in
    // Recovery are on this one: the other pages hold only restored or deleted files.
    const activity = {
      enabled: true, message: "", operations: [], backups: [], items: [],
      storedEntries: [held(11, "C:\\work\\payments\\a.txt"), held(12, "C:\\work\\payments\\b.txt")],
      storedEntriesNextBeforeId: 40,
      restorableEntriesTotal: 2,
      storedEntriesTotal: 95
    } as unknown as MutationActivityLog;
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null, mutationActivity: activity,
      mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: null, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [payments], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, runMutationRestoreAll: () => undefined,
      countRestorableFiles: list,
      onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined,
      onHistoryPageChange: () => undefined
    }));
    expect(html).toContain(">Restore all 2 files</button>");
    expect(html).toContain("2 files can be restored. Code Hangar never overwrites");
    expect(list).not.toHaveBeenCalled();
  });
});

describe("Forgotten projects counts only reasons that suggest the project was left alone", () => {
  it("uses the same two not-counted reasons in the backend and in the app", () => {
    const rust = read("../../../../crates/hangar-db/src/lib.rs");
    expect(rust).toContain('const LOST_SIGNALS_NOT_LEFT_ALONE: [&str; 2] = ["keyword_match", "partial_inventory"];');
    expect(rust).toContain(".filter(|signal| lost_project_signal_suggests_left_alone(signal))");
    expect(rust).toContain("Also noted, but not a sign it was left alone: {}.");
    expect(rust).toContain("Nothing suggests this {candidate_kind} has been left alone. It's listed only because: {}. {limit}");
    const discover = read("../views/DiscoverView.tsx");
    expect(discover).toContain('const LOST_SIGNALS_NOT_LEFT_ALONE = new Set(["keyword_match", "partial_inventory"]);');
  });

  it("gives the chip and the sentence the same answer in the demo data", async () => {
    const result = await fixtureApi.lostProjectCandidates({ minSizeBytes: 0, keyword: "fixture", includeFixtureProjects: true });
    expect(result.candidates.length).toBeGreaterThan(0);
    for (const candidate of result.candidates) {
      expect(candidate.signals).toContain("keyword_match");
      const counted = candidate.signals.filter((signal) => signal !== "keyword_match" && signal !== "partial_inventory").length;
      const expected = counted >= 3 ? "High" : counted >= 2 ? "Medium" : "Low";
      expect(candidate.confidence).toBe(expected);
      // The chip agrees with the backend code whenever a counted reason exists.
      expect(lostCandidateConfidence(candidate)).toBe(counted === 0 ? "" : expected);
      // "Matches your search word" is named apart, never as a sign of being left alone.
      expect(candidate.reason).toContain("matches your search word");
      expect(candidate.reason.split(". ")[0]).not.toContain("matches your search word");
      if (counted > 0) expect(candidate.reason).toContain("Also noted, but not a sign it was left alone: matches your search word.");
      expect(candidate.reason).toContain("It's a reason to look, not a reason to delete.");
    }
  });
});

describe("the status bar's Show filter isn't remembered at the next launch", () => {
  it("saves the filter the person chose, not the one Show turned on", () => {
    const storage = { setItem: vi.fn() };
    const savedProjectStatusFilterRef = { current: "ready" };
    const effect = execute<() => void>(persistenceEffect(), {
      window: { localStorage: storage },
      PROJECT_SORT_STORAGE_KEY: "sort", PROJECT_APP_FILTER_STORAGE_KEY: "app", PROJECT_STATUS_FILTER_STORAGE_KEY: "codehangar:project-status-filter",
      SESSION_SORT_STORAGE_KEY: "session-sort", SESSION_APP_FILTER_STORAGE_KEY: "session-app",
      projectSort: "name", projectAppFilter: "all", projectStatusFilter: "needs-scan", sessionSort: "recent", sessionAppFilter: "all",
      savedProjectStatusFilterRef
    });
    effect();
    expect(storage.setItem).toHaveBeenCalledWith("codehangar:project-status-filter", "ready");
    expect(storage.setItem).not.toHaveBeenCalledWith("codehangar:project-status-filter", "needs-scan");
  });

  it("Show leaves the saved choice alone; the sidebar filter and Clear update it", () => {
    const savedProjectStatusFilterRef = { current: "ready" };
    const setProjectStatusFilter = vi.fn();
    const show = hookArgument<() => void>("showOutOfDateProjects", {
      setProjectSidebarFocus: vi.fn(), setPaneCollapsed: vi.fn(), setSidebarCollapsed: vi.fn(),
      setProjectQuery: vi.fn(), setProjectAppFilter: vi.fn(), setProjectStatusFilter, setStatusText: vi.fn(),
      savedProjectStatusFilterRef
    });
    show();
    expect(setProjectStatusFilter).toHaveBeenCalledWith("needs-scan");
    expect(savedProjectStatusFilterRef.current).toBe("ready");

    const choose = execute<(event: { target: { value: string } }) => void>(
      jsxHandler("onChange", "savedProjectStatusFilterRef.current = chosen"),
      { savedProjectStatusFilterRef, setProjectStatusFilter }
    );
    choose({ target: { value: "needs-scan" } });
    expect(savedProjectStatusFilterRef.current).toBe("needs-scan");
    expect(setProjectStatusFilter).toHaveBeenLastCalledWith("needs-scan");

    const clear = hookArgument<() => void>("clearProjectListFilters", {
      setProjectQuery: vi.fn(), setProjectAppFilter: vi.fn(), setProjectStatusFilter, savedProjectStatusFilterRef
    });
    clear();
    expect(savedProjectStatusFilterRef.current).toBe("all");
    expect(setProjectStatusFilter).toHaveBeenLastCalledWith("all");
  });
});

describe("the whole-project cleanup check keeps the check, not a backup", () => {
  it("says so where it keeps an existing check", () => {
    expect(appText).not.toContain("backup already made for it is not silently dropped");
    expect(appText).toContain("check, not a backup: this starts outside Review & clean, and leaving");
    // The guard the comment relies on: leaving Review & clean unlinks the backup.
    expect(appText).toContain("const mutationReviewScopeKey = activeOperationPlan && primaryView === \"review\"");
    expect(appText).toContain("    mutationReviewScopeRef.current = mutationReviewScopeKey ? {} : null;\n    setMutationBackupId(null);\n  }, [mutationReviewScopeKey]);");
  });
});
