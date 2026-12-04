import { dispatchFileDraft, getFileDraftSnapshot } from "./fileDraftStore";
import { hasDraftChanges } from "./fileDrafts";
import { viewerConflictWhere, viewerThreeWayApply } from "./standalone/viewerThreeWay";
import type { ApplyOnTopResult } from "./views/project-center/types";

export type FileDraftApplyOnDiskOutcome =
  /** `onDisk` is the text the draft now starts from. */
  | { status: "applied"; onDisk: string }
  /** Nothing unsaved, or the draft was typed in, saved or discarded during the read. */
  | { status: "nothing" }
  | { status: "unchanged" }
  | { status: "unreadable" }
  /** `where` is null when the texts are too far apart to line up at all. */
  | { status: "conflict"; where: string | null };

/**
 * "Apply my changes on top of the file as it is now" for a project file,
 * offered when Review change found the file changed on disk under unsaved
 * edits. The person's edits (the text the draft started from to the draft)
 * are made in the file's current text, read again here, and the draft is
 * rebound to that text, so Review change and Save go through as usual and a
 * later save is refused if the file changes again. On a conflict nothing
 * changes. The text used is the one in the draft when the read returns, and
 * the reducer refuses the rebase if it changed after that, so nothing typed
 * is dropped. `readFresh` returns null when the file can't be read whole.
 */
export async function applyFileDraftOnTopOfDisk(key: string, readFresh: () => Promise<string | null>): Promise<FileDraftApplyOnDiskOutcome> {
  const start = getFileDraftSnapshot()[key];
  if (!start || !hasDraftChanges(start)) return { status: "nothing" };
  const onDisk = await readFresh();
  if (onDisk == null) return { status: "unreadable" };
  const draft = getFileDraftSnapshot()[key];
  if (!draft || !hasDraftChanges(draft) || draft.baseline !== start.baseline) return { status: "nothing" };
  if (onDisk === draft.baseline) return { status: "unchanged" };
  const merged = viewerThreeWayApply(draft.baseline, draft.text, onDisk);
  if (merged.status === "conflict") return { status: "conflict", where: merged.lines.length > 0 ? viewerConflictWhere(merged.lines) : null };
  dispatchFileDraft({ type: "rebaseOnDisk", key, baseline: onDisk, text: merged.text, fromText: draft.text, fromBaseline: draft.baseline });
  const now = getFileDraftSnapshot()[key];
  return now && now.baseline === onDisk && now.text === merged.text ? { status: "applied", onDisk } : { status: "nothing" };
}

export const FILE_DRAFT_APPLY_COPY = {
  applied: (name: string) => `Your edits are now made to ${name} as it is on disk now, as an unsaved change. Nothing is saved yet: Review change shows every difference first.`,
  alreadyThere: (name: string) => `${name} on disk already has your changes, so there's nothing left to save.`,
  unchanged: (name: string) => `${name} is still the text you started from, so there's nothing to apply. Press Review change again.`,
  unreadable: (name: string) => `Code Hangar couldn't read ${name} again as it is now, so your changes stay as they were. Try again in a moment.`,
  conflict: (name: string, where: string | null) => where
    ? `Your changes weren't applied to ${name}: ${where} of your text changed on disk too, so Code Hangar can't tell which to keep. Your text stays here as it is, unsaved. Follow the steps below.`
    : `Your changes weren't applied to ${name}: your text and the file on disk are too different to line up, so Code Hangar can't tell which to keep. Your text stays here as it is, unsaved. Follow the steps below.`,
  nothing: "Your text changed while Code Hangar was reading the file, so nothing was applied. Press Review change again."
};

/** The outcome in words for the changed-on-disk box. */
export function fileDraftApplyResult(outcome: FileDraftApplyOnDiskOutcome, name: string, key: string): ApplyOnTopResult {
  if (outcome.status === "applied") {
    const draft = getFileDraftSnapshot()[key];
    const message = draft && !hasDraftChanges(draft) ? FILE_DRAFT_APPLY_COPY.alreadyThere(name) : FILE_DRAFT_APPLY_COPY.applied(name);
    return { applied: true, message };
  }
  if (outcome.status === "conflict") return { applied: false, message: FILE_DRAFT_APPLY_COPY.conflict(name, outcome.where) };
  if (outcome.status === "unchanged") return { applied: false, message: FILE_DRAFT_APPLY_COPY.unchanged(name) };
  if (outcome.status === "unreadable") return { applied: false, message: FILE_DRAFT_APPLY_COPY.unreadable(name) };
  return { applied: false, message: FILE_DRAFT_APPLY_COPY.nothing };
}
