// WebView-memory only, next to viewerRecoveryStore.ts: only the Viewer's
// document view reads and writes these, so they ship in its lazy chunk.
import { getViewerMirror } from "./viewerRecoveryStore";

// The stamp (savedAt) of each file's kept draft the Viewer read and continued,
// or kept itself. A real save passes it so the backend deletes exactly that
// draft; without it after a Reopen, the save would leave a draft identical to
// the text just saved. Stamps only ever name drafts, never delete anything.
let draftStamps: Record<string, string> = {};

/** Mirror the mounted Viewer's draft stamps. */
export function rememberViewerDraftStamps(stamps: Record<string, string>) {
  draftStamps = { ...stamps };
}

/** The draft stamps a remounted Viewer starts from: none once the Viewer was closed. */
export function viewerDraftStampsAfterReopen(): Record<string, string> {
  const session = getViewerMirror().session;
  if (!session) return {};
  const open = new Set(session.tabs.map((tab) => tab.key));
  return Object.fromEntries(Object.entries(draftStamps).filter(([key]) => open.has(key)));
}
