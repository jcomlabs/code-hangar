// Review & clean: the longer "what stays" sentences only the Free up space
// panel and the Delete dialog show. They live apart from cleanupScopeWords.ts,
// which the app shell loads at start, so they ship with those lazy views.

import { cleanupNames, countedItems, retainedBreakdown, type ScopeCounts } from "./cleanupScopeWords";

/**
 * "node_modules is kept as one item: …" (live QA of 25 Sep 2026): the scan
 * measures a package, build or tool folder but doesn't list its files, so
 * nothing inside it is backed up or moved. Delete can include it (owner
 * decision of 26 Sep 2026). Null when there is none.
 */
export function unlistedFoldersLine(scope: ScopeCounts | null | undefined): string | null {
  if (!scope) return null;
  const { unlisted } = retainedBreakdown(scope);
  if (unlisted === 0) return null;
  const paths = scope.unlistedFolderPaths ?? [];
  const named = paths.length === unlisted ? cleanupNames(paths) : null;
  return unlisted === 1
    ? `${named ?? "A folder here"} is kept as one item: Code Hangar doesn't list the files inside it, so nothing in it is backed up or moved. You can include it when you delete.`
    : `${named ?? `${unlisted.toLocaleString()} folders here`} are kept as one item each: Code Hangar doesn't list the files inside them, so nothing in them is backed up or moved. You can include them when you delete.`;
}

/**
 * Folders kept as one item that Delete can include (every one but .ssh, which
 * always stays). Counted from the plan's paths when it lists them all.
 */
export function deletableUnlistedCount(scope: ScopeCounts | null | undefined): number {
  if (!scope) return 0;
  const { unlisted } = retainedBreakdown(scope);
  const paths = scope.unlistedFolderPaths ?? [];
  if (paths.length !== unlisted) return unlisted;
  return paths.filter((path) => !path.split(/[\\/]/).some((part) => part.toLowerCase() === ".ssh")).length;
}

/**
 * Why Delete… can't be pressed when the check has no file to delete, in the
 * true reason's words: never "private or shared" when nothing is either.
 */
export function nothingToDeleteReason(scope: ScopeCounts | null | undefined): string {
  if (!scope) return "Nothing here can be deleted: every item stays in the project.";
  const { unlisted, links, other } = retainedBreakdown(scope);
  const sentences: string[] = [];
  if (unlisted > 0) {
    const paths = scope.unlistedFolderPaths ?? [];
    const named = paths.length === unlisted ? cleanupNames(paths) : null;
    sentences.push(unlisted === 1
      ? `${named ?? "A folder here"} is kept as one item: Code Hangar doesn't list the files inside it, and it deletes only files it checked one by one.`
      : `${named ?? `${unlisted.toLocaleString()} folders here`} are kept as one item each: Code Hangar doesn't list the files inside them, and it deletes only files it checked one by one.`);
  }
  if (links > 0) {
    sentences.push(`${countedItems(links, "link")} (a junction or symbolic link) ${links === 1 ? "stays" : "stay"}: Code Hangar never follows or deletes a link.`);
  }
  if (scope.protectedFileCount > 0) {
    sentences.push(`${countedItems(scope.protectedFileCount, "private or protected file")} ${scope.protectedFileCount === 1 ? "stays" : "stay"}: Code Hangar never deletes ${scope.protectedFileCount === 1 ? "it" : "them"}.`);
  }
  if (other > 0) {
    sentences.push(`${countedItems(other, "shared or excluded file")} ${other === 1 ? "stays" : "stay"} where ${other === 1 ? "it is" : "they are"}.`);
  }
  if (sentences.length === 0) return "Nothing here can be deleted: this check found no files.";
  return `Nothing here can be deleted. ${sentences.join(" ")}`;
}
