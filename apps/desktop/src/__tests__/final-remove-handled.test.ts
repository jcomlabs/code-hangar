// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { handledFinalRemoveEntryIds, PERMANENTLY_DELETED_STATUSES } from "../finalRemoveHandled";
import type { FinalRemoveItemResult, MutationStoredEntry } from "../types";

const entry = (id: number, status: string): MutationStoredEntry => ({
  id, originalPath: `C:\\work\\f${id}.txt`, storedPath: `D:\\held\\f${id}.txt`, spaceRecovered: 0, status
});
const item = (entryId: number, state: FinalRemoveItemResult["state"]) => ({ entryId, state }) as FinalRemoveItemResult;

// Decides whether a connected app's permanent-delete request shows "Mark as handled"
// (which closes it) instead of Reject. A file still in the recovery folder must never qualify.
describe("which permanent-delete requests can be marked as handled", () => {
  it("counts only entries deleted permanently, never a held or restored one", () => {
    const stored = [
      entry(1, "quarantined"),
      entry(2, "purged"),
      entry(3, "final_removed"),
      entry(4, "permanently_deleted"),
      entry(5, "restored"),
      entry(6, "restore_content_mismatch")
    ];
    expect(handledFinalRemoveEntryIds(stored, null)).toEqual([2, 3, 4]);
    expect([...PERMANENTLY_DELETED_STATUSES].sort()).toEqual(["final_removed", "permanently_deleted", "purged"]);
  });

  it("adds items the last permanent delete reported deleted, not blocked or failed ones", () => {
    const result = { items: [item(7, "deleted"), item(8, "reconciledDeleted"), item(9, "blocked"), item(10, "deleteFailed"), item(12, "kept")] };
    expect(handledFinalRemoveEntryIds([], result)).toEqual([7, 8]);
    expect(handledFinalRemoveEntryIds([], undefined)).toEqual([]);
  });

  it("lists an id reported by both sources once", () => {
    expect(handledFinalRemoveEntryIds([entry(11, "purged")], { items: [item(11, "deleted")] })).toEqual([11]);
  });

  it("is what App passes to Settings, not an inline copy", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
    expect(app).toContain('import { handledFinalRemoveEntryIds as computeHandledFinalRemoveEntryIds } from "./finalRemoveHandled";');
    expect(app).toContain("computeHandledFinalRemoveEntryIds(mutationActivity?.storedEntries ?? [], finalRemoveResult)");
    expect(app).not.toContain('entry.status === "purged"');
  });
});
