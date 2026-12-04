export interface TreeKeyboardRow {
  id: number;
  nodeId: number | null;
  parentId: number | null;
  directory: boolean;
  expanded: boolean;
}

export type TreeKeyboardAction =
  | { kind: "focus" | "expand" | "collapse" | "activate"; id: number }
  | { kind: "none" };

export function isTreeNavigationKey(key: string): boolean {
  return ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End", "Enter", " "].includes(key);
}

/** This walk consumes only the children already supplied by the tree. It never
 * fetches another page, expands a directory or scans a filesystem. */
export function loadedTreeKeyboardRows<T extends { id: number; nodeId?: number | null; itemKind: string }>(
  roots: readonly T[],
  visibleChildren: (item: T) => readonly T[],
  isExpanded: (item: T) => boolean
): TreeKeyboardRow[] {
  const rows: TreeKeyboardRow[] = [];
  const seen = new Set<number>();
  const pending = roots.map((item) => ({ item, parentId: null as number | null })).reverse();
  while (pending.length > 0) {
    const { item, parentId } = pending.pop()!;
    if (seen.has(item.id)) continue;
    seen.add(item.id);
    const directory = item.itemKind === "directory";
    const expanded = directory && isExpanded(item);
    rows.push({ id: item.id, nodeId: item.nodeId ?? null, parentId, directory, expanded });
    if (expanded) {
      const children = visibleChildren(item);
      for (let index = children.length - 1; index >= 0; index -= 1) {
        pending.push({ item: children[index], parentId: item.id });
      }
    }
  }
  return rows;
}

/** One roving stop survives sorting/paging; if a folder closes around it, return
 * to the nearest visible ancestor before falling back to the selected file. */
export function treeTabStop(
  rows: readonly TreeKeyboardRow[],
  preferredId: number | null,
  activeNodeId: number | null,
  previousRows: readonly TreeKeyboardRow[] = []
): number | null {
  const visibleIds = new Set(rows.map((row) => row.id));
  const previous = new Map(previousRows.map((row) => [row.id, row]));
  const visited = new Set<number>();
  let candidate = preferredId;
  while (candidate !== null && !visited.has(candidate)) {
    if (visibleIds.has(candidate)) return candidate;
    visited.add(candidate);
    candidate = previous.get(candidate)?.parentId ?? null;
  }
  return rows.find((row) => activeNodeId !== null && row.nodeId === activeNodeId)?.id ?? rows[0]?.id ?? null;
}

/** Arrow keys move focus; Enter/Space activate through the same explicit row
 * action as a mouse click. Filtering forces ancestor paths open, so Left moves
 * to the parent instead of promising a collapse that the filter would undo. */
export function treeKeyboardAction(
  rows: readonly TreeKeyboardRow[],
  currentId: number,
  key: string,
  filtering = false
): TreeKeyboardAction {
  const index = rows.findIndex((row) => row.id === currentId);
  if (index < 0) return { kind: "none" };
  const row = rows[index];
  if (key === "Home") return { kind: "focus", id: rows[0].id };
  if (key === "End") return { kind: "focus", id: rows[rows.length - 1].id };
  if (key === "ArrowDown") return { kind: "focus", id: rows[Math.min(index + 1, rows.length - 1)].id };
  if (key === "ArrowUp") return { kind: "focus", id: rows[Math.max(index - 1, 0)].id };
  if (key === "ArrowRight" && row.directory) {
    if (!row.expanded) return { kind: "expand", id: row.id };
    if (rows[index + 1]?.parentId === row.id) return { kind: "focus", id: rows[index + 1].id };
  }
  if (key === "ArrowLeft") {
    if (row.directory && row.expanded && !filtering) return { kind: "collapse", id: row.id };
    if (row.parentId !== null) return { kind: "focus", id: row.parentId };
  }
  if (key === "Enter" || key === " ") return { kind: "activate", id: row.id };
  return { kind: "none" };
}
