import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import { ProjectFileTree } from "../views/project-center/FileTree";
import { isTreeNavigationKey, loadedTreeKeyboardRows, treeKeyboardAction, treeTabStop, type TreeKeyboardRow } from "../views/project-center/treeKeyboard";
import type { NavItem } from "../types";

const rows: TreeKeyboardRow[] = [
  { id: 1, nodeId: 11, parentId: null, directory: true, expanded: true },
  { id: 2, nodeId: 12, parentId: 1, directory: true, expanded: false },
  { id: 3, nodeId: 13, parentId: 1, directory: false, expanded: false },
  { id: 4, nodeId: 14, parentId: null, directory: false, expanded: false }
];

function item(id: number, displayName: string, children: NavItem[] | null = null): NavItem {
  return {
    id, nodeId: id + 10, projectId: 7, parentNavId: null,
    displayName, displayPath: `C:/project/${displayName}`, path: `C:/project/${displayName}`,
    itemKind: children ? "directory" : "file", children: children ?? [], childCount: children?.length ?? 0,
    priority: 0, isContext: false, isMarkdown: true, isSensitive: false, protectedLevel: null,
    fullyScanned: true, collapseDefault: false, scanError: null, cloudOnly: false,
    aggregateApparentBytes: null, aggregateAllocatedBytes: null, aggregatePhysicalBytes: null, aggregateBytesPartial: false
  };
}

describe("loaded file-tree keyboard navigation", () => {
  it("walks visible expanded rows only, without requesting children from closed folders", () => {
    const hidden = item(8, "not-loaded.md");
    const closed = item(2, "closed", [hidden]);
    const file = item(3, "README.md");
    const root = item(1, "docs", [closed, file]);
    const children = vi.fn((entry: NavItem) => entry.children);
    const result = loadedTreeKeyboardRows([root, item(4, "other.md")], children, (entry) => entry.id === 1);
    expect(result).toEqual(rows);
    expect(children).toHaveBeenCalledTimes(1);
    expect(children).toHaveBeenCalledWith(root);
  });

  it("bounds malformed repeated/cyclic loaded references", () => {
    const root = item(1, "loop", []);
    root.children = [root];
    expect(loadedTreeKeyboardRows([root, root], (entry) => entry.children, () => true)).toHaveLength(1);
  });

  it("keeps inventory placeholders keyboard-navigable without inventing a file identity", () => {
    const placeholder = { id: 9, itemKind: "directory", children: [] };
    expect(loadedTreeKeyboardRows([placeholder], (entry) => entry.children, () => false)).toEqual([
      { id: 9, nodeId: null, parentId: null, directory: true, expanded: false }
    ]);
  });

  it("moves through visible depth-first order and stops at the ends", () => {
    expect(treeKeyboardAction(rows, 1, "ArrowDown")).toEqual({ kind: "focus", id: 2 });
    expect(treeKeyboardAction(rows, 3, "ArrowDown")).toEqual({ kind: "focus", id: 4 });
    expect(treeKeyboardAction(rows, 4, "ArrowDown")).toEqual({ kind: "focus", id: 4 });
    expect(treeKeyboardAction(rows, 3, "ArrowUp")).toEqual({ kind: "focus", id: 2 });
    expect(treeKeyboardAction(rows, 1, "ArrowUp")).toEqual({ kind: "focus", id: 1 });
    expect(treeKeyboardAction(rows, 2, "Home")).toEqual({ kind: "focus", id: 1 });
    expect(treeKeyboardAction(rows, 2, "End")).toEqual({ kind: "focus", id: 4 });
  });

  it("separates expansion, entering children, collapse and return to parent", () => {
    expect(treeKeyboardAction(rows, 2, "ArrowRight")).toEqual({ kind: "expand", id: 2 });
    expect(treeKeyboardAction(rows, 1, "ArrowRight")).toEqual({ kind: "focus", id: 2 });
    expect(treeKeyboardAction(rows, 1, "ArrowLeft")).toEqual({ kind: "collapse", id: 1 });
    expect(treeKeyboardAction(rows, 3, "ArrowLeft")).toEqual({ kind: "focus", id: 1 });
    expect(treeKeyboardAction(rows, 4, "ArrowLeft")).toEqual({ kind: "none" });
    expect(treeKeyboardAction(rows, 3, "ArrowRight")).toEqual({ kind: "none" });
  });

  it("keeps filter-forced paths open and preserves explicit activation", () => {
    const filtered = rows.map((row) => row.id === 2 ? { ...row, expanded: true } : row);
    expect(treeKeyboardAction(filtered, 2, "ArrowLeft", true)).toEqual({ kind: "focus", id: 1 });
    expect(treeKeyboardAction(filtered, 1, "ArrowLeft", true)).toEqual({ kind: "none" });
    expect(treeKeyboardAction(rows, 3, "Enter")).toEqual({ kind: "activate", id: 3 });
    expect(treeKeyboardAction(rows, 3, " ")).toEqual({ kind: "activate", id: 3 });
    expect(treeKeyboardAction(rows, 3, "Delete")).toEqual({ kind: "none" });
    expect(isTreeNavigationKey("ArrowRight")).toBe(true);
    expect(isTreeNavigationKey("Tab")).toBe(false);
    expect(isTreeNavigationKey("Delete")).toBe(false);
  });

  it("retains one keyboard entry point across sorting, collapse and filtering", () => {
    expect(treeTabStop(rows, 3, 14)).toBe(3);
    expect(treeTabStop([...rows].reverse(), 3, 14)).toBe(3);
    expect(treeTabStop([...rows, { id: 5, nodeId: 15, parentId: null, directory: false, expanded: false }], 3, 14)).toBe(3);
    expect(treeTabStop([rows[0], rows[3]], 3, 14, rows)).toBe(1);
    expect(treeTabStop([rows[3]], 3, 14, rows)).toBe(4);
    expect(treeTabStop(rows, null, 13)).toBe(3);
    expect(treeTabStop(rows, 99, null)).toBe(1);
    expect(treeTabStop([], 3, 13, rows)).toBeNull();
  });

  it("renders nested tree semantics and exactly one entry tab stop, initially on the selected file", () => {
    const root = item(1, "docs", [item(2, "README.md")]);
    const html = renderToStaticMarkup(createElement(ProjectFileTree, {
      rootTreeItems: [root, item(3, "other.md")], activeNodeId: 12,
      expandedTree: new Set([1]), treePages: {}, treeLoading: new Set<string>(),
      toggleExpandedTree: vi.fn(), loadTreeChildren: vi.fn(), continueSubtreeScan: vi.fn(),
      explainFolder: vi.fn(), showTreeMenu: vi.fn(), showProtectedMetadata: false, openNode: vi.fn()
    }));
    expect(html.match(/role="tree"/g)).toHaveLength(1);
    expect(html.match(/role="group"/g)).toHaveLength(1);
    expect(html.match(/role="treeitem"/g)).toHaveLength(3);
    expect(html.match(/tabindex="0"/g)).toHaveLength(1);
    expect(html).toMatch(/role="treeitem"[^>]*aria-label="README.md"[^>]*aria-level="2"[^>]*aria-selected="true"[^>]*tabindex="0"/);
    expect(html).toMatch(/role="treeitem"[^>]*aria-label="docs"[^>]*aria-expanded="true"/);
    expect(html).toMatch(/class="tree-chevron"[^>]*tabindex="-1"/);
  });

  it("uses loaded page children for both rendered rows and the selected keyboard entry", () => {
    const root = item(1, "docs", [item(2, "stale.md")]);
    const loaded = item(7, "loaded.md");
    const html = renderToStaticMarkup(createElement(ProjectFileTree, {
      rootTreeItems: [root], activeNodeId: loaded.nodeId ?? null,
      expandedTree: new Set([1]),
      treePages: { "1": { items: [loaded], hasMore: false, nextOffset: 1, total: 1 } },
      treeLoading: new Set<string>(), toggleExpandedTree: vi.fn(),
      loadTreeChildren: vi.fn(), continueSubtreeScan: vi.fn(), explainFolder: vi.fn(),
      showTreeMenu: vi.fn(), showProtectedMetadata: false, openNode: vi.fn()
    }));
    expect(html).not.toContain("stale.md");
    expect(html.match(/role="treeitem"/g)).toHaveLength(2);
    expect(html.match(/tabindex="0"/g)).toHaveLength(1);
    expect(html).toMatch(/role="treeitem"[^>]*aria-label="loaded.md"[^>]*aria-level="2"[^>]*aria-selected="true"[^>]*tabindex="0"/);
  });
});
