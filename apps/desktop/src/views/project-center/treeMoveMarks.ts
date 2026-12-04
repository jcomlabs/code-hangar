import { createContext } from "react";
import type { NavItem } from "../../types";

// Kept apart from FileTree.tsx so App can provide the marks without loading the
// (deferred) project view's code at startup.

type SizedItem = Pick<NavItem, "itemKind" | "aggregateApparentBytes" | "aggregateAllocatedBytes" | "aggregatePhysicalBytes">;

/** The size a tree row shows: space on disk for a folder, the file's size for a file. */
export function treeItemDisplaySize(item: SizedItem) {
  if (item.itemKind === "directory") {
    return item.aggregatePhysicalBytes ?? item.aggregateAllocatedBytes ?? item.aggregateApparentBytes ?? null;
  }
  return item.aggregateApparentBytes ?? item.aggregatePhysicalBytes ?? item.aggregateAllocatedBytes ?? null;
}

/**
 * What a move to Recovery changed since the tree's last scan. The tree's rows
 * come from that scan, and a move doesn't scan again, so without these marks a
 * folder that left still showed its size ("movebatch 7.7 MB") and the folders
 * above it still counted it.
 */
export interface TreeMoveMarks {
  /** Projects whose files all moved to Recovery. */
  movedProjects: ReadonlySet<number>;
  /** Files and folders that moved to Recovery, by project (node ids). */
  movedNodes: ReadonlyMap<number, ReadonlySet<number>>;
  /** Folders whose size still counts what moved, by project: nav id to the size they showed when it moved. */
  staleSizes: ReadonlyMap<number, ReadonlyMap<number, number | null>>;
}

export const EMPTY_TREE_MOVE_MARKS: TreeMoveMarks = { movedProjects: new Set(), movedNodes: new Map(), staleSizes: new Map() };

/** Read by every row; App provides it after a move and clears it after a restore. */
export const TreeMoveMarksContext = createContext<TreeMoveMarks>(EMPTY_TREE_MOVE_MARKS);

/** The marks after one more move: `moved` node ids left; `staleFolders` are the rows above them, with the size they show now. */
export function addTreeMoveMarks(
  marks: TreeMoveMarks,
  projectId: number,
  change: { wholeProject?: boolean; moved?: Iterable<number>; staleFolders?: Iterable<SizedItem & Pick<NavItem, "id">> }
): TreeMoveMarks {
  const movedProjects = new Set(marks.movedProjects);
  if (change.wholeProject) movedProjects.add(projectId);
  const movedNodes = new Map(marks.movedNodes);
  const nodes = new Set(movedNodes.get(projectId) ?? []);
  for (const nodeId of change.moved ?? []) nodes.add(nodeId);
  if (nodes.size > 0) movedNodes.set(projectId, nodes);
  const staleSizes = new Map(marks.staleSizes);
  const stale = new Map(staleSizes.get(projectId) ?? []);
  // A folder already marked keeps the size from before the first move: the
  // backend's size doesn't change until a scan, so both are the same number.
  for (const folder of change.staleFolders ?? []) {
    if (!stale.has(folder.id)) stale.set(folder.id, treeItemDisplaySize(folder));
  }
  if (stale.size > 0) staleSizes.set(projectId, stale);
  return { movedProjects, movedNodes, staleSizes };
}

/**
 * "moved": the row (or a folder above it) moved to Recovery. "stale": a folder
 * above something that moved, still showing the size from before the move;
 * once a scan gives it a new size, the mark no longer applies.
 */
export function treeMoveMark(marks: TreeMoveMarks, item: NavItem, insideMoved = false): "moved" | "stale" | null {
  if (insideMoved || marks.movedProjects.has(item.projectId)) return "moved";
  if (item.nodeId != null && marks.movedNodes.get(item.projectId)?.has(item.nodeId)) return "moved";
  const stale = marks.staleSizes.get(item.projectId);
  if (stale?.has(item.id) && stale.get(item.id) === treeItemDisplaySize(item)) return "stale";
  return null;
}

/** A path as a move entry and a check item both name it: one spelling, so they compare. */
export function movePathKey(path: string) {
  return path.replace(/^\\\\\?\\/, "").replace(/\//g, "\\").replace(/\\+$/, "").toLocaleLowerCase("en-US");
}
