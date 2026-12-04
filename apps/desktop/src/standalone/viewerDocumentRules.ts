// Rules only the Viewer document views use (StandaloneDocumentView,
// StandalonePreviousVersions and what they import). They live apart from
// standaloneSession.ts and standaloneRouting.ts, which the app shell loads
// at start, so they ship in the Viewer's lazy chunk instead of the main one.
import { markdownDocumentLink } from "../views/project-center/markdownReader";
import { viewerIdentityKey, viewerPathKey } from "./standaloneRouting";
import { viewerDraftDirty, viewerMaybeSameFile, type ViewerDraft, type ViewerLastSave, type ViewerSession, type ViewerTab } from "./standaloneSession";

/**
 * Whether a followed link leads to the document already shown in `tab`: its
 * exact path, or (once the backend said which file each is) another spelling
 * of the same file. Such a link scrolls; it never opens a second tab.
 */
export function viewerLinkShowsDocument(
  link: { path: string; identity?: { finalPath?: string | null; volumeSerial?: string | null; fileId?: string | null } | null },
  tab: { key: string; identity?: string | null }
): boolean {
  if (viewerPathKey(link.path) === tab.key) return true;
  const identity = viewerIdentityKey(link.identity);
  return identity !== null && identity === tab.identity;
}

/** What a click on a link in a Viewer document asks for. */
export type ViewerLinkRequest =
  | { kind: "fragment"; fragment: string }
  | { kind: "path"; path: string; fragment: string | null }
  | { kind: "ignore" };

export function viewerLinkRequest(target: string | null | undefined): ViewerLinkRequest {
  if (target == null) return { kind: "ignore" };
  const { path, fragment } = markdownDocumentLink(target);
  if (!path) return fragment === null ? { kind: "ignore" } : { kind: "fragment", fragment };
  return { kind: "path", path, fragment };
}

export const VIEWER_LINK_OUTSIDE = "This link leads outside the folder you opened, so Code Hangar doesn't follow it. To read that file, use Open another file.";

export function viewerLinkMissing(target: string): string {
  return `Couldn't follow the link: ${target} isn't in this folder.`;
}

/**
 * The other tab whose edit keeps this one's editing off, if any. Two tabs that
 * may be one file share a single kept draft, and typing in each would save
 * over the other's. Once the backend has said which file each tab is, the same
 * file opened twice merges into one tab, and two different files (Notas.md and
 * notas.md in a folder the backend said tells case apart) never hold each
 * other back; otherwise tabs whose paths differ only in letter case count as
 * maybe one file, even with differing identities (one may be stale).
 * One has unsaved changes at a time: a tab with unsaved changes keeps the
 * other's editing off (and when both somehow have some, the one opened first
 * wins).
 */
export function viewerCaseTwinEditing(session: ViewerSession | null | undefined, key: string): ViewerTab | null {
  if (!session) return null;
  const index = session.tabs.findIndex((tab) => tab.key === key);
  if (index < 0) return null;
  const self = session.tabs[index];
  const ownDirty = viewerDraftDirty(session.drafts[key]);
  for (const [otherIndex, other] of session.tabs.entries()) {
    if (other.key === key || !viewerMaybeSameFile(self, other)) continue;
    if (viewerDraftDirty(session.drafts[other.key]) && (!ownDirty || otherIndex < index)) return other;
  }
  return null;
}

/**
 * What happens to a file's draft (its soft save in Code Hangar's data folder)
 * after its text changes. Nothing is done before the saved draft was read, or
 * while one waits to be continued, so a draft is never overwritten unseen.
 * Unsaved text is saved as the draft; text back to the file's own text leaves
 * nothing unsaved, so a draft on disk goes. A draft Code Hangar couldn't read
 * (`unreadable`) is neither saved over nor deleted: it may be the only copy of
 * what was typed.
 */
export function viewerDraftStep(input: { read: boolean; unreadable?: boolean; waiting: boolean; dirty: boolean; onDisk: boolean }): "none" | "save" | "forget" {
  if (!input.read || input.unreadable || input.waiting) return "none";
  if (input.dirty) return "save";
  return input.onDisk ? "forget" : "none";
}

/**
 * A kept draft Viewer doesn't bring back on its own: kept by an earlier Code
 * Hangar under the drive letter, before it told drives apart, and the file on
 * disk isn't the text it started from. It may be another drive's draft that
 * used the same letter, so the person chooses; it is never written over (new
 * typing is kept as this file's own draft).
 */
export function viewerDraftHeldBack(stored: { olderLayout?: boolean; fileMatches?: boolean } | null | undefined): boolean {
  return Boolean(stored?.olderLayout && !stored.fileMatches);
}

/** Undo last change puts back the text from before the last save, so it waits until nothing is unsaved. */
export function viewerUndoAvailable(lastSaved: ViewerLastSave | undefined | null, draft: ViewerDraft | undefined | null): boolean {
  return Boolean(lastSaved) && !viewerDraftDirty(draft);
}

/**
 * The older file hash a continued draft keeps: a kept draft made from an
 * older text of the file, or null when it was made from the file as it is now.
 */
export function viewerContinuedDraftBase(storedBaseHash: string, baselineHash: string): string | null {
  return storedBaseHash !== baselineHash ? storedBaseHash : null;
}

/**
 * The hash a draft is kept against. A continued draft keeps the older hash it
 * was made from, so "the file changed after this draft was saved" is still said
 * after every autosave and the next time the file opens.
 */
export function viewerDraftBase(continuedFrom: string | null | undefined, baselineHash: string): string {
  return continuedFrom ?? baselineHash;
}

/**
 * Whether a put back may replace the editor's text: only when nothing was
 * typed after it began. `startText` is the text when it began (undefined: no
 * draft then). Text typed meanwhile is kept, never replaced.
 */
export function viewerPutBackKeepsTyping(startText: string | undefined, now: ViewerDraft | undefined | null): boolean {
  return Boolean(now && viewerDraftDirty(now) && now.text !== startText);
}
