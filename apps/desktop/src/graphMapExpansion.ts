import type { GraphMap, OutOfDateLinkScan } from "./types";

export const INITIAL_GRAPH_MAP_LIMIT = 300;
export const GRAPH_MAP_EXPANSION_BATCH = 500;

export function graphMapItemCounts(map: GraphMap): { loadedItems: number; totalItems: number } {
  const loadedItems = map.nodes.filter((node) => node.graphKind !== "project").length;
  return {
    loadedItems,
    totalItems: Math.max(loadedItems, map.totalNodes - 1)
  };
}

export function nextGraphMapExpansionLimit(map: GraphMap, batchSize = GRAPH_MAP_EXPANSION_BATCH): number | null {
  if (map.nodes.length >= map.totalNodes) return null;
  // The backend reconstructs the bounded map for each request. Grow geometrically
  // after the minimum batch so a large, explicitly requested map does not repeat
  // the same full local inventory work hundreds of times.
  const minimumNextLimit = map.nodes.length + Math.max(1, batchSize);
  const doubledLimit = map.nodes.length * 2;
  return Math.min(map.totalNodes, Math.max(minimumNextLimit, doubledLimit));
}

/**
 * A "Load all items" batch lists the scans that didn't finish (from Code Hangar's list)
 * but skips the look at the folders on disk. Its list wins for those; the first load's
 * disk findings (changed, missing, can't be opened) stay for folders the batch doesn't list.
 */
export function mergeBatchOutOfDateScans(previous: OutOfDateLinkScan[] | undefined, batch: GraphMap): OutOfDateLinkScan[] | undefined {
  if (batch.foldersChecked !== false) return batch.outOfDateScans ?? previous;
  // A folder the first load found missing or unopenable stays that (a re-scan can't
  // fix it), even though the batch, which didn't look, lists its unfinished scan.
  const gone = new Map((previous ?? [])
    .filter((scan) => scan.reason === "missing" || scan.reason === "unreachable")
    .map((scan) => [scan.scanRootId, scan]));
  const fromBatch = (batch.outOfDateScans ?? []).map((scan) => gone.get(scan.scanRootId) ?? scan);
  const listed = new Set(fromBatch.map((scan) => scan.scanRootId));
  const fromDisk = (previous ?? []).filter((scan) => scan.reason !== "not_fully_scanned" && scan.reason !== "part_unreadable" && !listed.has(scan.scanRootId));
  return [...fromBatch, ...fromDisk];
}
