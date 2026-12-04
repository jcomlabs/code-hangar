import { hasDraftChanges, type FileDrafts } from "./fileDrafts";
import type { ValueDraftSnapshot } from "./valueDrafts";

/** Catalog removal invalidates draft membership IDs. Read current memory, never discard or rebase. */
export function catalogRemovalDraftCount(
  projectIds: readonly number[] | null,
  fileDrafts: FileDrafts,
  valueDrafts: ValueDraftSnapshot
) {
  const affected = (projectId: number) => projectIds === null || projectIds.includes(projectId);
  return Object.values(fileDrafts).filter((draft) => affected(draft.projectId) && hasDraftChanges(draft)).length
    + Object.values(valueDrafts).reduce((count, file) => count + (affected(file.projectId) ? file.drafts.length : 0), 0);
}
