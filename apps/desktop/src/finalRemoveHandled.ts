import type { FinalRemoveBatchResult, MutationStoredEntry } from "./types";

/** Stored-entry statuses that mean the copy was deleted permanently. */
export const PERMANENTLY_DELETED_STATUSES: ReadonlySet<string> = new Set(["purged", "final_removed", "permanently_deleted"]);

/**
 * Recovery entries Code Hangar has seen deleted permanently: a stored entry in
 * one of the deleted statuses, or an item the last permanent delete reported as
 * deleted. A connected app's permanent-delete request for one of these shows
 * "Mark as handled" instead of Reject. A file still in the recovery folder, or
 * one whose delete was blocked or failed, is never in this list.
 */
export function handledFinalRemoveEntryIds(
  storedEntries: readonly MutationStoredEntry[],
  finalRemoveResult: Pick<FinalRemoveBatchResult, "items"> | null | undefined
): number[] {
  const ids = new Set<number>();
  for (const entry of storedEntries) {
    if (PERMANENTLY_DELETED_STATUSES.has(entry.status)) ids.add(entry.id);
  }
  for (const item of finalRemoveResult?.items ?? []) {
    if (item.state === "deleted" || item.state === "reconciledDeleted") ids.add(item.entryId);
  }
  return Array.from(ids);
}
