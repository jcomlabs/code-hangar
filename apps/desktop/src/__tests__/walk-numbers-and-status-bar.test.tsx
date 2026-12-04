// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import { ProjectFileTree } from "../views/project-center/FileTree";
import { addTreeMoveMarks, EMPTY_TREE_MOVE_MARKS, movePathKey, treeMoveMark, TreeMoveMarksContext, type TreeMoveMarks } from "../views/project-center/treeMoveMarks";
import { recoveryStatusBanner, type RecoverySummary } from "../views/RecoveryView";
import { scanRootFilterCountLabel } from "../views/SettingsView";
import { fileChangeContext, footprintShareLabel } from "../views/OverviewView";
import type { NavItem } from "../types";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;

function navItem(id: number, displayName: string, options: Partial<NavItem> = {}): NavItem {
  return {
    id, nodeId: id + 100, projectId: 7, parentNavId: null,
    displayName, displayPath: displayName, path: displayName,
    itemKind: "directory", children: [], childCount: 0,
    priority: 0, isContext: false, isMarkdown: false, isSensitive: false, protectedLevel: null,
    fullyScanned: true, collapseDefault: false, scanError: null, cloudOnly: false,
    aggregateApparentBytes: 7_700_000, aggregateAllocatedBytes: 7_700_000, aggregatePhysicalBytes: 7_700_000, aggregateBytesPartial: false,
    ...options
  };
}

function renderTree(rootTreeItems: NavItem[], marks: TreeMoveMarks, expanded: number[] = []) {
  return renderToStaticMarkup(createElement(TreeMoveMarksContext.Provider, { value: marks }, createElement(ProjectFileTree, {
    rootTreeItems, activeNodeId: null,
    expandedTree: new Set(expanded), treePages: {}, treeLoading: new Set<string>(),
    toggleExpandedTree: vi.fn(), loadTreeChildren: vi.fn(), continueSubtreeScan: vi.fn(),
    explainFolder: vi.fn(), showTreeMenu: vi.fn(), showProtectedMetadata: false, openNode: vi.fn()
  })));
}

describe("the file tree after a move to Recovery", () => {
  it("says a folder that moved is in Recovery instead of showing its old size", () => {
    const movebatch = navItem(2, "movebatch", { children: [navItem(3, "inside.bin", { itemKind: "file" })], childCount: 1 });
    const before = renderTree([movebatch], EMPTY_TREE_MOVE_MARKS);
    expect(before).toContain("7.3 MB");
    const marks = addTreeMoveMarks(EMPTY_TREE_MOVE_MARKS, 7, { moved: [movebatch.nodeId as number] });
    const html = renderTree([movebatch], marks, [2]);
    expect(html).not.toContain("7.3 MB");
    // The folder and what's inside it, never a size from before the move.
    expect(html.match(/Moved to Recovery/g)).toHaveLength(2);
  });

  it("shows the folders above it as 'was' their old size, until a scan gives them a new one", () => {
    const parent = navItem(1, "project-root", { nodeId: 50 });
    const marks = addTreeMoveMarks(EMPTY_TREE_MOVE_MARKS, 7, { moved: [102], staleFolders: [parent] });
    expect(treeMoveMark(marks, parent)).toBe("stale");
    expect(renderTree([parent], marks)).toContain("was 7.3 MB");
    // Rescanned: its size changed, so the size shown is the new one, unmarked.
    const rescanned = { ...parent, aggregatePhysicalBytes: 1_000, aggregateAllocatedBytes: 1_000, aggregateApparentBytes: 1_000 };
    expect(treeMoveMark(marks, rescanned)).toBeNull();
    expect(renderTree([rescanned], marks)).not.toContain("was ");
    // Another project's rows are never marked.
    expect(treeMoveMark(marks, { ...parent, projectId: 8 })).toBeNull();
  });

  it("marks every row of a project that moved as a whole, and keeps the first size a folder was marked with", () => {
    const marks = addTreeMoveMarks(EMPTY_TREE_MOVE_MARKS, 7, { wholeProject: true });
    expect(treeMoveMark(marks, navItem(9, "anything"))).toBe("moved");
    const folder = navItem(1, "root");
    const first = addTreeMoveMarks(EMPTY_TREE_MOVE_MARKS, 7, { staleFolders: [folder] });
    const second = addTreeMoveMarks(first, 7, { staleFolders: [{ ...folder, aggregatePhysicalBytes: 5 }] });
    expect(second.staleSizes.get(7)?.get(1)).toBe(7_700_000);
    expect(EMPTY_TREE_MOVE_MARKS.movedNodes.size).toBe(0);
  });

  it("compares a moved file's path the way the move entry and the check item spell it", () => {
    expect(movePathKey("\\\\?\\C:\\Projects\\A\\movebatch\\")).toBe(movePathKey("c:/projects/a/movebatch"));
  });

  it("marks the tree after a move and clears the marks after any restore, in App", () => {
    expect(app).toContain("void markTreeAfterMove(activeOperationPlan, result);");
    expect(app).toContain("<TreeMoveMarksContext.Provider value={treeMoveMarks}>");
    const after = app.slice(app.indexOf("const afterRestoreSent = useCallback"), app.indexOf("}, [refreshFinalRemovePreview]);", app.indexOf("const afterRestoreSent = useCallback")));
    expect(after).toContain("setTreeMoveMarks(EMPTY_TREE_MOVE_MARKS);");
    expect(after).toContain("void refreshFinalRemovePreview();");
    expect(app.match(/if \(dispatched\) afterRestoreSent\(\);/g)).toHaveLength(2);
    expect(app).toContain("if (restoreSent) afterRestoreSent();");
  });
});

describe("numbers next to each other agree", () => {
  const summary = (heldFiles: number, appListings = 0) => ({
    heldFiles, appListings, restorableNow: heldFiles + appListings,
    storedRecords: heldFiles, resolvedStoredRecords: 0, verifiedBackups: 0, totalBackups: 0, diskActions: 1, failedActions: 0
  }) as RecoverySummary;

  it("says Recovery's count is this page's when there are more pages", () => {
    expect(recoveryStatusBanner(summary(80), { pageShowsEveryFile: false })).toBe("On this page, 80 files can be restored. Code Hangar never overwrites a file that's already there.");
    expect(recoveryStatusBanner(summary(3), { pageShowsEveryFile: true })).toBe("3 files can be restored. Code Hangar never overwrites a file that's already there.");
    expect(recoveryStatusBanner(summary(3))).toBe("3 files can be restored. Code Hangar never overwrites a file that's already there.");
    expect(recoveryStatusBanner(summary(0, 2), { pageShowsEveryFile: false })).toBe("2 AI app project lists can be restored. Code Hangar never overwrites a file that's already there.");
  });

  it("says every page's total once the backend sends it, without \"on this page\"", () => {
    const withTotal = (onPage: number, total: number, appListings = 0) => ({
      ...summary(onPage, appListings), heldFilesTotal: total, restorableNow: total + appListings
    }) as RecoverySummary;
    expect(recoveryStatusBanner(withTotal(80, 102), { pageShowsEveryFile: false })).toBe("102 files can be restored. Code Hangar never overwrites a file that's already there.");
    expect(recoveryStatusBanner(withTotal(0, 102, 1), { pageShowsEveryFile: false })).toBe("102 files + 1 AI app project list can be restored. Code Hangar never overwrites a file that's already there.");
    expect(recoveryStatusBanner(withTotal(0, 0), { pageShowsEveryFile: false })).toBe("Nothing to restore. Below is what Code Hangar did before.");
  });

  it("counts project folders matching a filter only when the filter narrows the list", () => {
    expect(scanRootFilterCountLabel(7, 7)).toBeNull();
    expect(scanRootFilterCountLabel(3, 7)).toBe("3 of 7 match");
  });

  it("never shows 0.0% for a project that takes space", () => {
    expect(footprintShareLabel(0.01, 4_096)).toBe("<0.1%");
    expect(footprintShareLabel(0.06, 4_096)).toBe("0.1%");
    expect(footprintShareLabel(3.46, 1)).toBe("3.5%");
    expect(footprintShareLabel(42.4, 1)).toBe("42%");
    expect(footprintShareLabel(0, 0)).toBe("0.0%");
  });

  it("names the apps a changed project is used with as the app list does", () => {
    expect(fileChangeContext({ apps: ["antigravity", "claude", "codex", "cursor", "hermes"] })).toBe("Used with: Antigravity, Claude +3");
    expect(fileChangeContext({ apps: ["codex"] })).toBe("Used with: ChatGPT");
    expect(fileChangeContext({ apps: ["Some New Tool"] })).toBe("Used with: Some New Tool");
    expect(fileChangeContext({ apps: [] })).toBe("No AI app lists this project");
  });
});

describe("the status bar", () => {
  function rule(selector: string) {
    const start = styles.indexOf(`${selector} {`);
    expect(start).toBeGreaterThan(-1);
    return styles.slice(start, styles.indexOf("}", start));
  }

  it("keeps the message, the hint and background work on one line, ending in an ellipsis", () => {
    for (const selector of [".statusbar .statusbar-message", ".statusbar .hover-help", ".statusbar .background-work"]) {
      const body = rule(selector);
      expect(body).toContain("white-space: nowrap;");
      expect(body).toContain("text-overflow: ellipsis;");
      expect(body).not.toContain("line-clamp");
    }
    expect(app).toContain('aria-atomic="true" title={statusText}>{statusText}</span>');
    expect(app).toContain('<span className="hover-help" title={hoverHelp ?? undefined}>');
  });

  it("gives a running scan's progress its own line and hides the hint meanwhile", () => {
    const scan = rule(".statusbar.has-scan,\n.statusbar.has-scan.has-hover-help");
    expect(scan).toContain('"message action"');
    expect(scan).toContain('"scan scan"');
    expect(scan).not.toContain('"message action help"');
    expect(rule(".statusbar.has-scan.has-hover-help .hover-help")).toContain("display: none;");
  });

  it("is light in the light theme and keeps its black bar in OLED", () => {
    const bar = rule(".statusbar");
    expect(bar).toContain("background: linear-gradient(180deg, #f7f9fc 0%, #eef2f7 100%);");
    expect(bar).toContain("color: #243446;");
    expect(styles).toMatch(/\.app-shell\[data-theme="oled"\] \.statusbar \{\s*border-color: #1a1a1a;\s*background: #000;/);
    expect(styles).toContain('.app-shell[data-theme="oled"] .statusbar .hover-help {\n  color: #f3f7fb;');
    expect(styles).toContain('.app-shell[data-theme="oled"] .statusbar .statusbar-action-slot > button,');
  });
});
