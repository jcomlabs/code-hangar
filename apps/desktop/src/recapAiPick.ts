import type { SessionChangeSet } from "./types";

export type RecapAiMode = "story" | "learn" | "check";

/** One edit picked to be explained, and the changes it was picked in. */
export type RecapPick = { filePath: string; editIndex: number; changes: SessionChangeSet };

/** The pick and the mode to show with these changes. After the changes were read again the same
 * file and number can be another edit, so an earlier pick no longer counts. */
export function recapPickShown(pick: RecapPick | null, mode: RecapAiMode, changes: SessionChangeSet): {
  selection: RecapPick | null;
  mode: RecapAiMode;
} {
  if (!pick || pick.changes === changes) return { selection: pick, mode };
  return { selection: null, mode: mode === "learn" ? "story" : mode };
}

export const ANSWER_ABOUT_EARLIER_CHANGES =
  "The changes were read again while the AI was answering, so that answer isn't shown. Ask again to explain the changes below.";
