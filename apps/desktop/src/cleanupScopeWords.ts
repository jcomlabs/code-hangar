// Review & clean: what stays, in words, from the cleanup check's own counts
// (the plan's mutationScope). Small on purpose: the Free up space panel, the
// Delete dialog and the move confirmation all read it, and it ships in both
// editions (no AI words). The longer sentences only the Free up space panel
// and the Delete dialog show are in cleanupScopeReasons.ts.

import type { OperationPlan } from "./types";

export type ScopeCounts = NonNullable<OperationPlan["mutationScope"]>;

/** "a, b and c". */
export function cleanupNames(paths: string[]): string {
  if (paths.length <= 1) return paths[0] ?? "";
  return `${paths.slice(0, -1).join(", ")} and ${paths[paths.length - 1]}`;
}

/** "1 link" / "3 links". */
export function countedItems(count: number, one: string, many = `${one}s`) {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`;
}

/** How many retained entries are folders kept as one item, links and files. */
export function retainedBreakdown(scope: ScopeCounts) {
  const unlisted = Math.max(0, scope.unlistedFolderCount ?? 0);
  const links = Math.max(0, scope.linkCount ?? 0);
  return { unlisted, links, other: Math.max(0, scope.retainedCount - unlisted - links) };
}

/** "1 folder kept as one item, 1 link and 2 shared or excluded items": what stays, by kind. */
export function retainedItemsPhrase(scope: ScopeCounts): string {
  const { unlisted, links, other } = retainedBreakdown(scope);
  const parts: string[] = [];
  if (unlisted > 0) parts.push(`${countedItems(unlisted, "folder")} kept as one item`);
  if (links > 0) parts.push(countedItems(links, "link"));
  if (other > 0 || parts.length === 0) parts.push(countedItems(other, "shared or excluded item"));
  return cleanupNames(parts);
}
