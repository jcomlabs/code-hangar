// The Viewer's own state. It never touches projects, tabs, the selected
// project, the workspace preview or Recent: closing Viewer returns to the
// workspace exactly as it was, because the workspace was never changed.
import { preserveDraftBom, preserveDraftLineEndings } from "../fileDrafts";
import type { FilePreview } from "../types";
import { viewerFileName, viewerIdentityKey, viewerParentFolder, viewerPathFoldKey, viewerPathKey } from "./standaloneRouting";
import type { StandaloneDocument, StandaloneFolderEntry, StandaloneFolderListing, StandaloneOldCopyLocation } from "./standaloneTypes";

export type ViewerMode = "rendered" | "source" | "edit";

/** A folder the person opened, or the folder of a file they opened. Links resolve only inside it. */
export interface ViewerPlace {
  key: string;
  root: string;
  kind: "file" | "folder";
  /** A folder place opens its starting file (README, AGENTS…) once. */
  startingFileChosen: boolean;
}

export interface ViewerTab {
  key: string;
  path: string;
  name: string;
  placeKey: string;
  /** False until the project list confirmed this file is outside your projects. */
  resolved: boolean;
  /** The project this file turned out to be in: it stays readable here, and is edited there. */
  projectRoot: string | null;
  /** The project list couldn't be checked for this file, so editing stays off. */
  checkFailed: boolean;
  mode: ViewerMode;
  doc: StandaloneDocument | null;
  /** The cold-start first frame, shown until the full document arrives. */
  firstFrame: FilePreview | null;
  loadSeq: number;
  loading: boolean;
  needsLoad: boolean;
  error: string | null;
  /** A section to scroll to once the document is shown. */
  pendingFragment: string | null;
  /**
   * Which file this is (viewerIdentityKey), as the backend read it from the
   * opened handle on the latest load (replaced by every load). Equal
   * identities are one file (one tab). Tabs whose paths differ only in letter
   * case are treated as maybe one file (viewerCaseTwinEditing) unless known to
   * be two (viewerKnownCaseDistinct).
   */
  identity?: string | null;
  /**
   * From the same read as `identity`, replaced on every load: the path Windows
   * gave the opened file, and whether its folder tells letter case apart (the
   * draft key's own decision). Two tabs whose paths differ only in letter case
   * are two files only when both say their folder tells case apart and their
   * final paths differ (viewerMaybeSameFile).
   */
  finalPath?: string | null;
  caseSensitiveFolder?: boolean | null;
}

export interface ViewerDraft {
  baseline: string;
  baselineHash: string;
  text: string;
  /** The text last saved as this file's draft in Code Hangar's data folder,
   * if any. Changes equal to it survive closing Code Hangar. */
  kept?: string | null;
  /**
   * Typed while a put back ran: still bound to the text it was typed over, so
   * Save is refused until the person chooses "Apply my changes on top of the
   * restored version" (draftRebase) or Discard. Never applied on its own.
   */
  afterPutBack?: boolean;
  /** blake3 of the text that put back wrote: applying binds to it (the file must still be exactly that). */
  restoredHash?: string | null;
  /**
   * Set when applying found edits that overlap what the put back changed:
   * nothing was applied, and the person can only copy their text or discard
   * it. Says which lines of their text conflict.
   */
  putBackConflict?: string | null;
}

export interface ViewerListing {
  status: "loading" | "ready" | "error";
  listing: StandaloneFolderListing | null;
  error: string | null;
}

export interface ViewerSession {
  places: ViewerPlace[];
  activePlaceKey: string;
  tabs: ViewerTab[];
  activeKey: string | null;
  /** The newest request that owns focus; older requests still open, in the background. */
  focusSeq: number;
  listUnavailable: boolean;
  listings: Record<string, ViewerListing>;
  expanded: Record<string, true>;
  editOn: Record<string, true>;
  drafts: Record<string, ViewerDraft>;
  lastSaved: Record<string, ViewerLastSave>;
  /**
   * Other spellings of an open file (viewerPathKey → its tab's key), learnt
   * when a tab opened under one turned out to be the same file as a tab
   * already open: opening, checking or handing off that spelling reaches the
   * one tab. Missing from a state mirrored by an earlier Viewer.
   */
  aliases?: Record<string, string>;
}

/** The last real save of a file: Undo last change puts its old copy (`notas.old.md`) back. */
export interface ViewerLastSave {
  /** blake3 of the file after the save: the undo refuses if the file changed since. */
  afterHash: string;
  /** blake3 of the old copy holding the text from before: the undo refuses if that copy changed. */
  oldCopyHash: string;
  oldCopyName: string | null;
  /** Where that copy is (Code Hangar's folder or next to the file). */
  oldCopyLocation?: StandaloneOldCopyLocation | null;
}

export interface ViewerState {
  session: ViewerSession | null;
}

export const INITIAL_VIEWER_STATE: ViewerState = { session: null };

export type ViewerAction =
  | { type: "openFile"; path: string; placeRoot?: string | null; placeKind?: "file" | "folder"; resolved: boolean; firstFrame?: FilePreview | null; mode?: ViewerMode; seq?: number; focus?: boolean; fragment?: string | null }
  | { type: "openFolder"; root: string; seq?: number; focus?: boolean }
  | { type: "activate"; key: string }
  | { type: "activatePlace"; key: string }
  | { type: "close"; key: string }
  | { type: "handOff"; path: string; discardChanges?: boolean }
  | { type: "markResolved"; path?: string }
  | { type: "inProject"; path: string; projectRoot: string }
  | { type: "checkFailed"; path: string }
  | { type: "listUnavailable" }
  | { type: "setMode"; key: string; mode: ViewerMode }
  | { type: "reload"; key: string }
  | { type: "docLoading"; key: string; seq: number }
  | { type: "docLoaded"; key: string; seq: number; doc: StandaloneDocument }
  | { type: "docFailed"; key: string; seq: number; error: string }
  | { type: "fragmentShown"; key: string }
  | { type: "listingLoading"; placeKey: string; relativePath: string }
  | { type: "listingLoaded"; placeKey: string; relativePath: string; listing: StandaloneFolderListing }
  | { type: "listingFailed"; placeKey: string; relativePath: string; error: string }
  | { type: "toggleExpanded"; placeKey: string; relativePath: string; expanded?: boolean }
  | { type: "startingFileChosen"; placeKey: string }
  | { type: "editOn"; key: string }
  | { type: "draftStart"; key: string; baseline: string; baselineHash: string }
  | { type: "draftChange"; key: string; text: string }
  | { type: "draftDiscard"; key: string }
  | { type: "draftKept"; key: string; text: string }
  | { type: "saved"; key: string; content: string; afterHash: string; oldCopyHash?: string | null; oldCopyName?: string | null; oldCopyLocation?: StandaloneOldCopyLocation | null }
  /**
   * The file was put back. `keepDraft`: text typed while it was being put back
   * stays (never replaced); `restoredHash` is the hash of the text the put
   * back wrote, which applying that text later binds to.
   */
  | { type: "restored"; key: string; keepDraft?: boolean; restoredHash?: string | null }
  /**
   * "Apply my changes on top of the restored version": the person's edits
   * (from the text they were typed over to their text) were applied onto the
   * restored file (`baseline`, read again with its hash) giving `text`, an
   * unsaved draft of it, so Save binds to the restored text. Refused unless
   * the draft is still exactly `fromText`, the text the edits were taken from.
   */
  | { type: "draftRebase"; key: string; baseline: string; baselineHash: string; text: string; fromText: string }
  /** Applying found edits that overlap the put back's: nothing is applied; `where` says which lines. */
  | { type: "draftPutBackConflict"; key: string; where: string; fromText: string }
  /**
   * "Apply my changes on top of the file as it is now", after Review change
   * found the file changed on disk under unsaved edits: the person's edits
   * (from `baseline` to their text) were applied onto the file as it is now
   * (`baseline`, read again with its hash) giving `text`. Refused unless the
   * draft is still exactly `fromText` and still bound to `fromBaselineHash`,
   * and never for text kept after a put back (that has its own choice).
   */
  | { type: "draftRebaseOnDisk"; key: string; baseline: string; baselineHash: string; text: string; fromText: string; fromBaselineHash: string }
  | { type: "exit" };

/**
 * The open tab for this path: its own, or the tab another spelling of the
 * same file merged into (ViewerSession.aliases).
 */
export function viewerTabFor(session: ViewerSession | null | undefined, path: string): ViewerTab | null {
  if (!session) return null;
  const key = viewerPathKey(path);
  const target = session.tabs.some((tab) => tab.key === key) ? key : session.aliases?.[key];
  return target === undefined ? null : session.tabs.find((tab) => tab.key === target) ?? null;
}

/**
 * Known to be two files although their paths differ only in letter case: both
 * reads said their folder tells case apart (the draft key keeps letter case
 * there, so they never share a kept draft) and gave different final paths. A
 * differing identity alone never says so: one of them may be stale (a tool
 * replaced the file by a rename since that tab read it), and in a folder that
 * doesn't tell case apart both spellings share one kept draft.
 */
function viewerKnownCaseDistinct(a: ViewerTab, b: ViewerTab): boolean {
  if (a.caseSensitiveFolder !== true || b.caseSensitiveFolder !== true) return false;
  if (!a.finalPath || !b.finalPath) return false;
  return viewerPathKey(a.finalPath) !== viewerPathKey(b.finalPath);
}

/**
 * Whether two tabs may be one file: one identity is one file; paths equal
 * apart from letter case are maybe one file unless known to be two
 * (viewerKnownCaseDistinct).
 */
export function viewerMaybeSameFile(a: ViewerTab, b: ViewerTab): boolean {
  if (a.identity && b.identity && a.identity === b.identity) return true;
  if (viewerPathFoldKey(a.path) !== viewerPathFoldKey(b.path)) return false;
  return !viewerKnownCaseDistinct(a, b);
}

/** A draft kept after a put back: marked for the person's choice and bound to what the put back wrote. */
function keptAfterPutBack(draft: ViewerDraft, restoredHash: string | null | undefined): ViewerDraft {
  const next: ViewerDraft = { ...draft, afterPutBack: true };
  delete next.putBackConflict;
  if (restoredHash) next.restoredHash = restoredHash;
  else delete next.restoredHash;
  return next;
}

/** A section link needs the rendered heading. If the tab is being edited, keep
 * the editor open and let the pending jump wait until the reader is shown. */
function withLinkedSection(tab: ViewerTab, fragment: string | null | undefined): ViewerTab {
  if (fragment == null) return tab;
  return {
    ...tab,
    pendingFragment: fragment,
    mode: tab.mode === "source" ? "rendered" : tab.mode,
    needsLoad: tab.needsLoad || tab.mode === "source"
  };
}

/**
 * Fold the tab `fromKey` (just found to be the same file as `intoKey`) into
 * `intoKey`: one tab per file. Its spelling becomes an alias, a section it
 * was opened for is scrolled to in the one tab, and it takes focus if the
 * folded tab had it. Only a tab with nothing unsaved and nothing to undo is
 * folded (the caller checks).
 */
function foldTab(session: ViewerSession, fromKey: string, intoKey: string): ViewerSession {
  const from = session.tabs.find((tab) => tab.key === fromKey);
  const into = session.tabs.find((tab) => tab.key === intoKey);
  if (!from || !into) return session;
  let next = removeTab(session, fromKey);
  next = updateTab(next, intoKey, (tab) => {
    const projectRoot = tab.projectRoot ?? from.projectRoot;
    const resolved = projectRoot === null && (tab.resolved || from.resolved);
    return withLinkedSection({
      ...tab,
      projectRoot,
      resolved,
      checkFailed: resolved || projectRoot !== null ? false : tab.checkFailed || from.checkFailed
    }, from.pendingFragment);
  });
  const aliases: Record<string, string> = {};
  for (const [alias, target] of Object.entries(session.aliases ?? {})) aliases[alias] = target === fromKey ? intoKey : target;
  aliases[fromKey] = intoKey;
  next = { ...next, aliases };
  if (session.activeKey === fromKey) next = { ...next, activeKey: intoKey, activePlaceKey: into.placeKey };
  // A file place made only for the folded spelling goes with it.
  const place = next.places.find((candidate) => candidate.key === from.placeKey);
  if (place && place.kind === "file" && place.key !== into.placeKey && !next.tabs.some((tab) => tab.placeKey === place.key)) {
    next = { ...next, places: next.places.filter((candidate) => candidate.key !== place.key), activePlaceKey: next.activePlaceKey === place.key ? into.placeKey : next.activePlaceKey };
  }
  return next;
}

export function listingKey(placeKey: string, relativePath: string): string {
  return `${placeKey}|${viewerPathKey(relativePath)}`;
}

function emptySession(): ViewerSession {
  return {
    places: [],
    activePlaceKey: "",
    tabs: [],
    activeKey: null,
    focusSeq: 0,
    listUnavailable: false,
    listings: {},
    expanded: {},
    editOn: {},
    drafts: {},
    lastSaved: {}
  };
}

function withoutKey<T>(record: Record<string, T>, key: string): Record<string, T> {
  if (!(key in record)) return record;
  const next = { ...record };
  delete next[key];
  return next;
}

function withPlace(session: ViewerSession, root: string, kind: "file" | "folder"): { session: ViewerSession; place: ViewerPlace } {
  const key = viewerPathKey(root);
  const existing = session.places.find((place) => place.key === key);
  if (existing) {
    // Opening a folder that was first a file's folder upgrades it to a folder place.
    if (kind === "folder" && existing.kind === "file") {
      const upgraded = { ...existing, kind };
      return { session: { ...session, places: session.places.map((place) => place.key === key ? upgraded : place) }, place: upgraded };
    }
    return { session, place: existing };
  }
  const place: ViewerPlace = { key, root, kind, startingFileChosen: kind === "file" };
  return { session: { ...session, places: [...session.places, place] }, place };
}

function takesFocus(session: ViewerSession, seq: number | undefined, focus: boolean | undefined): boolean {
  if (focus === false) return false;
  return seq == null || seq >= session.focusSeq;
}

/**
 * The folder list with the size of the file at `pathKey` (a viewerPathKey) brought up to date.
 * Each level is listed once, so without this a row kept the size it had when its level was read:
 * after a real save it still showed 37 B for a file that had become 64 B. Only plain file rows
 * change; a hidden or locked row never gains a size. Unchanged input comes back as is.
 */
export function withListedFileSize(listings: Record<string, ViewerListing>, pathKey: string, sizeBytes: number): Record<string, ViewerListing> {
  const stale = (entry: StandaloneFolderEntry) => entry.kind === "file" && !entry.reason && entry.sizeBytes !== sizeBytes && viewerPathKey(entry.path) === pathKey;
  let next: Record<string, ViewerListing> | null = null;
  for (const [key, level] of Object.entries(listings)) {
    const listing = level.listing;
    if (!listing || !listing.entries.some(stale)) continue;
    next ??= { ...listings };
    next[key] = { ...level, listing: { ...listing, entries: listing.entries.map((entry) => stale(entry) ? { ...entry, sizeBytes } : entry) } };
  }
  return next ?? listings;
}

function updateTab(session: ViewerSession, key: string, update: (tab: ViewerTab) => ViewerTab): ViewerSession {
  let changed = false;
  const tabs = session.tabs.map((tab) => {
    if (tab.key !== key) return tab;
    changed = true;
    return update(tab);
  });
  return changed ? { ...session, tabs } : session;
}

function removeTab(session: ViewerSession, key: string): ViewerSession {
  const index = session.tabs.findIndex((tab) => tab.key === key);
  if (index < 0) return session;
  const tabs = session.tabs.filter((tab) => tab.key !== key);
  let activeKey = session.activeKey;
  let activePlaceKey = session.activePlaceKey;
  if (activeKey === key) {
    const removed = session.tabs[index];
    const samePlace = tabs.filter((tab) => tab.placeKey === removed.placeKey);
    const next = samePlace.at(-1) ?? tabs[Math.min(index, tabs.length - 1)] ?? null;
    activeKey = next?.key ?? null;
    if (next) activePlaceKey = next.placeKey;
  }
  const aliases = session.aliases && Object.values(session.aliases).includes(key)
    ? Object.fromEntries(Object.entries(session.aliases).filter(([, target]) => target !== key))
    : session.aliases;
  return {
    ...session,
    tabs,
    activeKey,
    activePlaceKey,
    ...(aliases === session.aliases ? {} : { aliases }),
    drafts: withoutKey(session.drafts, key),
    editOn: withoutKey(session.editOn, key),
    lastSaved: withoutKey(session.lastSaved, key)
  };
}

/** A session with nothing left to show closes itself. */
function settle(session: ViewerSession): ViewerSession | null {
  if (session.tabs.length > 0) return session;
  const folders = session.places.filter((place) => place.kind === "folder");
  if (folders.length === 0) return null;
  const places = folders;
  const activePlaceKey = places.some((place) => place.key === session.activePlaceKey) ? session.activePlaceKey : places[0].key;
  return { ...session, places, activePlaceKey };
}

export function viewerReducer(state: ViewerState, action: ViewerAction): ViewerState {
  if (action.type === "exit") return { session: null };
  if (action.type === "openFile") {
    const base = state.session ?? emptySession();
    // Another spelling of a file already open reaches its tab, with no new place.
    const aliasedTab = viewerTabFor(base, action.path);
    const aliasedPlace = aliasedTab && aliasedTab.key !== viewerPathKey(action.path) ? base.places.find((candidate) => candidate.key === aliasedTab.placeKey) : undefined;
    const placeRoot = action.placeRoot || viewerParentFolder(action.path);
    const { session: withRoot, place } = aliasedTab && aliasedPlace
      ? { session: base, place: aliasedPlace }
      : withPlace(base, placeRoot, action.placeKind ?? "file");
    const key = aliasedTab && aliasedPlace ? aliasedTab.key : viewerPathKey(action.path);
    const existing = withRoot.tabs.find((tab) => tab.key === key);
    let session: ViewerSession;
    if (existing) {
      session = updateTab(withRoot, key, (tab) => withLinkedSection({
        ...tab,
        resolved: tab.resolved || action.resolved,
        firstFrame: tab.doc ? tab.firstFrame : action.firstFrame ?? tab.firstFrame,
        error: tab.doc ? tab.error : null,
        needsLoad: tab.doc ? tab.needsLoad : true
      }, action.fragment));
    } else {
      const tab: ViewerTab = {
        key,
        path: action.path,
        name: viewerFileName(action.path),
        placeKey: place.key,
        resolved: action.resolved,
        projectRoot: null,
        checkFailed: false,
        mode: action.mode ?? "rendered",
        doc: null,
        firstFrame: action.firstFrame ?? null,
        loadSeq: 0,
        loading: false,
        needsLoad: true,
        error: null,
        pendingFragment: action.fragment ?? null
      };
      session = { ...withRoot, tabs: [...withRoot.tabs, tab] };
    }
    if (takesFocus(session, action.seq, action.focus)) {
      const tab = session.tabs.find((candidate) => candidate.key === key)!;
      session = { ...session, activeKey: key, activePlaceKey: tab.placeKey, focusSeq: Math.max(session.focusSeq, action.seq ?? session.focusSeq) };
    } else if (!state.session) {
      // The first document of a new session is always shown.
      session = { ...session, activeKey: key, activePlaceKey: place.key };
    }
    return { session };
  }
  if (action.type === "openFolder") {
    const base = state.session ?? emptySession();
    const { session: withRoot, place } = withPlace(base, action.root, "folder");
    let session = withRoot;
    if (!state.session || takesFocus(session, action.seq, action.focus)) {
      session = { ...session, activePlaceKey: place.key, activeKey: null, focusSeq: Math.max(session.focusSeq, action.seq ?? session.focusSeq) };
    }
    return { session };
  }
  const session = state.session;
  if (!session) return state;
  switch (action.type) {
    case "activate": {
      const tab = session.tabs.find((candidate) => candidate.key === action.key);
      if (!tab) return state;
      return { session: { ...session, activeKey: tab.key, activePlaceKey: tab.placeKey } };
    }
    case "activatePlace": {
      if (!session.places.some((place) => place.key === action.key)) return state;
      const tab = session.tabs.filter((candidate) => candidate.placeKey === action.key).at(-1) ?? null;
      return { session: { ...session, activePlaceKey: action.key, activeKey: tab?.key ?? null } };
    }
    case "close":
      return { session: settle(removeTab(session, action.key)) };
    case "handOff": {
      // Every tab that may be this file (letter case aside) goes to the project:
      // in a folder that doesn't tell case apart they are the same file.
      const keys = viewerCaseTwinKeys(session, action.path);
      if (keys.length === 0) return state;
      // Unsaved changes are never dropped by a hand-off: only the person discards them.
      if (keys.some((key) => viewerDraftDirty(session.drafts[key])) && !action.discardChanges) return state;
      return { session: settle(keys.reduce(removeTab, session)) };
    }
    case "markResolved": {
      const key = action.path == null ? null : viewerTabFor(session, action.path)?.key ?? viewerPathKey(action.path);
      return { session: { ...session, tabs: session.tabs.map((tab) => (key === null || tab.key === key) && tab.projectRoot === null ? { ...tab, resolved: true, checkFailed: false } : tab) } };
    }
    case "inProject":
      // Read-only here: a file in one of your projects is edited in that project.
      // A tab that may be the same file (letter case aside) turns read-only too.
      return { session: viewerCaseTwinKeys(session, action.path).reduce((current, key) => updateTab(current, key, (tab) => ({ ...tab, resolved: false, projectRoot: action.projectRoot, checkFailed: false })), session) };
    case "checkFailed":
      // Only a file still being checked: a file already confirmed keeps its editing.
      return { session: updateTab(session, viewerTabFor(session, action.path)?.key ?? viewerPathKey(action.path), (tab) => tab.resolved || tab.projectRoot !== null ? tab : { ...tab, checkFailed: true }) };
    case "listUnavailable":
      return { session: { ...session, listUnavailable: true } };
    case "setMode":
      return { session: updateTab(session, action.key, (tab) => {
        const reload = (tab.mode === "rendered") !== (action.mode === "rendered");
        return { ...tab, mode: action.mode, needsLoad: tab.needsLoad || reload };
      }) };
    case "reload":
      return { session: updateTab(session, action.key, (tab) => ({ ...tab, needsLoad: true, error: null })) };
    case "docLoading":
      return { session: updateTab(session, action.key, (tab) => ({ ...tab, loadSeq: action.seq, loading: true, needsLoad: false, error: null })) };
    case "docLoaded": {
      const identity = viewerIdentityKey(action.doc.identity);
      const loaded = updateTab(session, action.key, (tab) => tab.loadSeq !== action.seq ? tab : {
        ...tab,
        doc: action.doc,
        name: action.doc.preview.displayName || tab.name,
        loading: false,
        error: null,
        // Replaced on every load, never kept from an earlier read: the file
        // may have been replaced since (a rename by another tool gives a new
        // file ID). A document that doesn't say leaves it unknown, so the
        // careful letter-case rule applies.
        identity,
        finalPath: identity ? action.doc.identity?.finalPath ?? null : null,
        caseSensitiveFolder: identity ? action.doc.identity?.caseSensitiveFolder ?? null : null
      });
      if (loaded === session || !session.tabs.some((tab) => tab.key === action.key && tab.loadSeq === action.seq)) return { session: loaded };
      // A save or a put back reloads the document, which reads the file's size again: the
      // folder list's row follows it instead of keeping the size from when the level was listed.
      const size = action.doc.facts?.sizeBytes ?? action.doc.preview.sizeBytes;
      const listings = size == null ? loaded.listings : withListedFileSize(loaded.listings, action.key, size);
      const sized = listings === loaded.listings ? loaded : { ...loaded, listings };
      // Another tab already shows this same file (another spelling of it, in a
      // folder that doesn't tell letter case apart): one tab per file. A tab
      // with unsaved text or an undo waiting is never folded; the case-twin
      // rule keeps the two apart instead.
      const twin = identity ? sized.tabs.find((tab) => tab.key !== action.key && tab.identity === identity) : undefined;
      if (twin && !viewerDraftDirty(sized.drafts[action.key]) && !sized.lastSaved[action.key]) return { session: foldTab(sized, action.key, twin.key) };
      return { session: sized };
    }
    case "docFailed":
      return { session: updateTab(session, action.key, (tab) => tab.loadSeq !== action.seq ? tab : { ...tab, loading: false, error: action.error }) };
    case "fragmentShown":
      return { session: updateTab(session, action.key, (tab) => ({ ...tab, pendingFragment: null })) };
    case "listingLoading":
    case "listingLoaded":
    case "listingFailed": {
      const key = listingKey(action.placeKey, action.relativePath);
      const current = session.listings[key];
      const next: ViewerListing = action.type === "listingLoading"
        ? { status: "loading", listing: current?.listing ?? null, error: null }
        : action.type === "listingLoaded"
          ? { status: "ready", listing: action.listing, error: null }
          : { status: "error", listing: null, error: action.error };
      return { session: { ...session, listings: { ...session.listings, [key]: next } } };
    }
    case "toggleExpanded": {
      const key = listingKey(action.placeKey, action.relativePath);
      const expand = action.expanded ?? !session.expanded[key];
      return { session: { ...session, expanded: expand ? { ...session.expanded, [key]: true } : withoutKey(session.expanded, key) } };
    }
    case "startingFileChosen":
      return { session: { ...session, places: session.places.map((place) => place.key === action.placeKey ? { ...place, startingFileChosen: true } : place) } };
    case "editOn":
      return { session: { ...session, editOn: { ...session.editOn, [action.key]: true } } };
    case "draftStart":
      if (session.drafts[action.key]) return state;
      return { session: { ...session, drafts: { ...session.drafts, [action.key]: { baseline: action.baseline, baselineHash: action.baselineHash, text: action.baseline } } } };
    case "draftChange": {
      const draft = session.drafts[action.key];
      if (!draft) return state;
      // The textarea hands back LF only: keep the file's own line endings and BOM.
      const text = preserveDraftBom(preserveDraftLineEndings(action.text, draft.baseline), draft.baseline);
      return { session: { ...session, drafts: { ...session.drafts, [action.key]: { ...draft, text } } } };
    }
    case "draftDiscard":
      return { session: { ...session, drafts: withoutKey(session.drafts, action.key) } };
    case "draftKept": {
      const draft = session.drafts[action.key];
      if (!draft || draft.kept === action.text) return state;
      return { session: { ...session, drafts: { ...session.drafts, [action.key]: { ...draft, kept: action.text } } } };
    }
    case "saved":
      return { session: {
        ...updateTab(session, action.key, (tab) => ({ ...tab, needsLoad: true })),
        drafts: { ...session.drafts, [action.key]: { baseline: action.content, baselineHash: action.afterHash, text: action.content } },
        // Undo needs the old copy the save kept; without one there is nothing to put back.
        lastSaved: action.oldCopyHash
          ? { ...session.lastSaved, [action.key]: { afterHash: action.afterHash, oldCopyHash: action.oldCopyHash, oldCopyName: action.oldCopyName ?? null, ...(action.oldCopyLocation ? { oldCopyLocation: action.oldCopyLocation } : {}) } }
          : withoutKey(session.lastSaved, action.key)
      } };
    case "restored":
      // The file on disk changed underneath the shown document: forget it, so
      // the editor can't start a draft from the text that was just replaced.
      // Text typed while the put back ran is never dropped: it stays, still
      // bound to the text it was typed over, so saving it is refused rather
      // than writing over what was put back, until the person chooses to
      // apply it on top of the restored version (draftRebase) or discard it.
      return { session: {
        ...updateTab(session, action.key, (tab) => ({ ...tab, doc: null, firstFrame: null, needsLoad: true })),
        drafts: action.keepDraft && session.drafts[action.key]
          ? { ...session.drafts, [action.key]: keptAfterPutBack(session.drafts[action.key], action.restoredHash) }
          : withoutKey(session.drafts, action.key),
        lastSaved: withoutKey(session.lastSaved, action.key)
      } };
    case "draftRebase": {
      const draft = session.drafts[action.key];
      // Only text kept after a put back, only when the person chose it, never
      // after a conflict, and only onto the text the edits were taken from.
      if (!draft?.afterPutBack || draft.putBackConflict || draft.text !== action.fromText) return state;
      const rebased: ViewerDraft = { baseline: action.baseline, baselineHash: action.baselineHash, text: action.text };
      if (draft.kept != null) rebased.kept = draft.kept;
      return { session: { ...session, drafts: { ...session.drafts, [action.key]: rebased } } };
    }
    case "draftPutBackConflict": {
      const draft = session.drafts[action.key];
      if (!draft?.afterPutBack || draft.text !== action.fromText) return state;
      return { session: { ...session, drafts: { ...session.drafts, [action.key]: { ...draft, putBackConflict: action.where } } } };
    }
    case "draftRebaseOnDisk": {
      const draft = session.drafts[action.key];
      if (!draft || draft.afterPutBack || draft.text !== action.fromText || draft.baselineHash !== action.fromBaselineHash) return state;
      const rebased: ViewerDraft = { baseline: action.baseline, baselineHash: action.baselineHash, text: action.text };
      if (draft.kept != null) rebased.kept = draft.kept;
      return { session: { ...session, drafts: { ...session.drafts, [action.key]: rebased } } };
    }
    default:
      return state;
  }
}

export function viewerDraftDirty(draft: ViewerDraft | undefined | null): boolean {
  return Boolean(draft && draft.text !== draft.baseline);
}

/** Unsaved Viewer changes: text that differs from the file. */
export function viewerDirtyCount(state: ViewerState): number {
  const session = state.session;
  if (!session) return 0;
  return Object.values(session.drafts).filter(viewerDraftDirty).length;
}

/** Unsaved changes whose latest text isn't saved as a draft yet, so closing
 * would lose it. A change already kept as a draft comes back when the file is
 * opened in Viewer again. */
export function viewerDraftUnkept(draft: ViewerDraft | undefined | null): boolean {
  return Boolean(draft && viewerDraftDirty(draft) && draft.kept !== draft.text);
}

/** Viewer changes the close guard asks about, next to project drafts: only
 * those not yet kept as a draft. */
export function viewerUnkeptCount(state: ViewerState): number {
  const session = state.session;
  if (!session) return 0;
  return Object.values(session.drafts).filter(viewerDraftUnkept).length;
}

/** The names of the files viewerUnkeptCount counts, in tab order, so closing Viewer can name them. */
export function viewerUnkeptNames(state: ViewerState): string[] {
  const session = state.session;
  if (!session) return [];
  const keys = Object.keys(session.drafts).filter((key) => viewerDraftUnkept(session.drafts[key]));
  const inTabs = session.tabs.filter((tab) => keys.includes(tab.key));
  const withoutTab = keys.filter((key) => !inTabs.some((tab) => tab.key === key));
  return [...inTabs.map((tab) => tab.name), ...withoutTab.map((key) => viewerFileName(key))];
}

export function viewerActiveTab(session: ViewerSession | null): ViewerTab | null {
  if (!session || session.activeKey == null) return null;
  return session.tabs.find((tab) => tab.key === session.activeKey) ?? null;
}

export function viewerActivePlace(session: ViewerSession | null): ViewerPlace | null {
  if (!session) return null;
  return session.places.find((place) => place.key === session.activePlaceKey) ?? null;
}

/**
 * The keys of the open tabs that may be this path's file: its own tab (or the
 * one another spelling merged into), any tab the backend found to be the same
 * file, and any whose path differs only in letter case (one file in a folder
 * that doesn't tell case apart) unless both reads said the folder tells case
 * apart and gave different final paths (viewerKnownCaseDistinct).
 */
export function viewerCaseTwinKeys(session: ViewerSession | null | undefined, path: string): string[] {
  if (!session) return [];
  const own = viewerTabFor(session, path);
  const fold = viewerPathFoldKey(path);
  return session.tabs.filter((tab) => {
    if (!own) return viewerPathFoldKey(tab.path) === fold;
    if (tab.key === own.key || viewerMaybeSameFile(own, tab)) return true;
    // Another spelling that reached `own` (an alias): its letter-case twins too.
    return viewerPathFoldKey(tab.path) === fold && !viewerKnownCaseDistinct(own, tab);
  }).map((tab) => tab.key);
}

/** Whether a Viewer tab for this path (letter case aside) has changes that aren't saved. */
export function viewerHasUnsavedChanges(state: ViewerState, path: string): boolean {
  const session = state.session;
  return viewerCaseTwinKeys(session, path).some((key) => viewerDraftDirty(session?.drafts[key]));
}

/**
 * The names, as their tabs spell them, of the Viewer tabs for this path (letter
 * case aside) with unsaved changes: a hand-off question names the files whose
 * changes it would discard, which in a folder that tells case apart may not be
 * the file being opened.
 */
export function viewerUnsavedFileNames(state: ViewerState, path: string): string[] {
  const session = state.session;
  if (!session) return [];
  const names = viewerCaseTwinKeys(session, path)
    .filter((key) => viewerDraftDirty(session.drafts[key]))
    .map((key) => session.tabs.find((tab) => tab.key === key)?.name)
    .filter((name): name is string => typeof name === "string" && name.length > 0);
  return [...new Set(names)];
}

/** The mode a tab was showing, so a Source choice made while checking survives the move to its project. */
export function viewerTabMode(state: ViewerState, path: string): ViewerMode | null {
  const tabs = state.session?.tabs ?? [];
  const exact = viewerTabFor(state.session, path);
  if (exact) return exact.mode;
  // A tab that may be the same file under other letter case is handed off too.
  const twins = viewerCaseTwinKeys(state.session, path);
  return tabs.find((tab) => twins.includes(tab.key))?.mode ?? null;
}

/** The backend mode a tab needs, and whether the loaded document already matches it. */
export function viewerTabNeedsLoad(tab: ViewerTab): boolean {
  if (tab.loading) return false;
  if (tab.needsLoad) return true;
  if (!tab.doc) return !tab.error;
  const wanted = tab.mode === "rendered" ? "rendered" : "source";
  return tab.doc.preview.mode !== wanted && !tab.error;
}
