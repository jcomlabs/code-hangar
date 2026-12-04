// WebView-memory only, like fileDraftStore: the Viewer's state lives in a
// reducer inside App, so a display error that unmounts App would take the
// Viewer's unsaved text with it. The mounted Viewer mirrors its state here;
// the crash screen lists the text not yet kept as a draft, and Reopen starts
// the Viewer again from this copy. Nothing here is written to disk.
import { INITIAL_VIEWER_STATE, viewerDraftUnkept, type ViewerState } from "./standaloneSession";

let mirrored: ViewerState = INITIAL_VIEWER_STATE;
const listeners = new Set<() => void>();

export function mirrorViewerState(state: ViewerState) {
  if (state === mirrored) return;
  mirrored = state;
  for (const listener of listeners) listener();
}
export function getViewerMirror(): ViewerState { return mirrored; }
export function subscribeViewerMirror(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

/** The Viewer's unsaved text not yet kept as a draft: closing or a full reload would lose it. */
export function viewerUnkeptTexts(state: ViewerState): { key: string; title: string; text: string }[] {
  const session = state.session;
  if (!session) return [];
  return Object.entries(session.drafts).filter(([, draft]) => viewerDraftUnkept(draft)).map(([key, draft]) => {
    const tab = session.tabs.find((candidate) => candidate.key === key);
    return { key: `viewer:${key}`, title: tab ? `${tab.name} in the Viewer (${tab.path})` : `Viewer: ${key}`, text: draft.text };
  });
}

/**
 * The state a remounted Viewer starts from: the mirrored one, with the reads
 * the unmounted Viewer left unfinished marked to run again (their answers
 * went to a Viewer that is gone). Drafts, tabs and edit choices stay.
 */
export function viewerStateAfterReopen(initial: ViewerState = INITIAL_VIEWER_STATE): ViewerState {
  const session = mirrored.session;
  if (!session) return initial;
  const listings = Object.fromEntries(Object.entries(session.listings).map(([key, listing]) => [key, listing.status === "loading"
    ? { status: "error" as const, listing: null, error: "Code Hangar stopped reading this folder. Try again." }
    : listing]));
  const tabs = session.tabs.map((tab) => tab.loading ? { ...tab, loading: false, needsLoad: true } : tab);
  return { session: { ...session, tabs, listings } };
}
