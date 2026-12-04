import { useCallback, useEffect, useLayoutEffect, useMemo, useReducer, useRef } from "react";

import type { FilePreview, PreviewMode } from "../types";
import { standaloneApi as defaultApi, viewerErrorText, type StandaloneReadApi } from "./standaloneApi";
import { viewerPathKey, viewerStartingFile } from "./standaloneRouting";
import {
  INITIAL_VIEWER_STATE,
  listingKey,
  viewerActivePlace,
  viewerActiveTab,
  viewerDirtyCount,
  viewerUnkeptCount,
  viewerUnkeptNames,
  viewerHasUnsavedChanges,
  viewerReducer,
  viewerTabFor,
  viewerTabMode,
  viewerTabNeedsLoad,
  type ViewerAction,
  type ViewerMode,
  type ViewerSession,
  type ViewerState
} from "./standaloneSession";
import { mirrorViewerState, viewerStateAfterReopen } from "./viewerRecoveryStore";

/**
 * Whether a file reached from inside Viewer (a folder row, a followed link, a
 * folder's starting file) is in one of your projects. A folder that isn't in
 * your projects can still hold one, so every such file is checked.
 */
export type ViewerPathCheckResult =
  | { status: "outside" }
  | { status: "inProject"; projectRoot: string }
  | { status: "unavailable" };
export type ViewerPathCheck = (path: string) => Promise<ViewerPathCheckResult>;

export interface StandaloneSessionOptions {
  /** Without a check, a file reached from inside Viewer stays read-only. */
  checkPath?: ViewerPathCheck;
}

/** Checks one file reached from inside Viewer and records the answer on its tab. */
export async function runViewerPathCheck(path: string, check: ViewerPathCheck | undefined, dispatch: (action: ViewerAction) => void): Promise<ViewerPathCheckResult> {
  let result: ViewerPathCheckResult;
  try {
    result = check ? await check(path) : { status: "unavailable" };
  } catch {
    result = { status: "unavailable" };
  }
  if (result.status === "outside") dispatch({ type: "markResolved", path });
  else if (result.status === "inProject") dispatch({ type: "inProject", path, projectRoot: result.projectRoot });
  else dispatch({ type: "checkFailed", path });
  return result;
}

/** A file reached from inside Viewer opens unchecked: the folder being outside your projects says nothing about the files in it. */
export function viewerInnerOpenAction(path: string, placeRoot: string | null | undefined, placeKind: "file" | "folder" | undefined, fragment: string | null): ViewerAction {
  return { type: "openFile", path, placeRoot, placeKind, resolved: false, fragment };
}

export interface StandaloneSessionHandle {
  session: ViewerSession | null;
  dirtyCount: number;
  /** Unsaved changes not yet kept as a draft: closing would lose these. */
  unkeptCount: number;
  /** The names of those files, in tab order, so closing Viewer can name them. */
  unkeptNames?: readonly string[];
  dispatch: (action: ViewerAction) => void;
  /** A file opened from Windows. `resolved: false` until the project list has been checked. */
  openFromWindows: (request: { path: string; firstFrame?: FilePreview | null; resolved: boolean; seq?: number; focus?: boolean; mode?: PreviewMode }) => void;
  /** A folder opened from Windows with Read it in Viewer: listed one level at a time. */
  openFolderFromWindows: (root: string, seq?: number) => void;
  /** Open another file inside the Viewer (a listing row or a followed link). */
  openFile: (path: string, placeRoot?: string | null, fragment?: string | null) => void;
  markResolved: (path?: string) => void;
  markListUnavailable: () => void;
  /** The check for a file shown before the list was ready didn't finish: it stays readable, with editing off. */
  markCheckFailed: (path: string) => void;
  /**
   * Hands a path that belongs to a project over to that project: its Viewer tab
   * closes. Returns the mode it was showing. A tab with unsaved changes stays
   * open unless discardChanges says the person chose to discard them.
   */
  handOff: (path: string, options?: { discardChanges?: boolean }) => ViewerMode | null;
  isOpenInViewer: (path: string) => boolean;
  hasUnsavedChanges: (path: string) => boolean;
  expand: (placeKey: string, relativePath: string) => void;
  exit: () => void;
  stateRef: { readonly current: ViewerState };
}

/**
 * The Viewer's state and its reads. Every read goes through the path-based
 * Viewer commands, so nothing here creates a project, a scan or a Recent item.
 */
export function useStandaloneSession(api: StandaloneReadApi = defaultApi, options: StandaloneSessionOptions = {}): StandaloneSessionHandle {
  // Reopen after a display error starts again from the Viewer's last state, so
  // its unsaved text isn't lost with the App that held it (viewerRecoveryStore).
  const [state, rawDispatch] = useReducer(viewerReducer, INITIAL_VIEWER_STATE, viewerStateAfterReopen);
  const stateRef = useRef<ViewerState>(state);
  stateRef.current = state;
  // What this Viewer started from: a session only after a Reopen.
  const restoredRef = useRef<ViewerState>(state);
  const loadSeqRef = useRef(0);
  const checkPathRef = useRef(options.checkPath);
  checkPathRef.current = options.checkPath;
  useLayoutEffect(() => {
    mirrorViewerState(state);
  }, [state]);

  // Reducer-first dispatch keeps stateRef exact between renders, so handOff and
  // isOpenInViewer see a document opened a moment ago in the same event loop.
  const dispatch = useCallback((action: ViewerAction) => {
    stateRef.current = viewerReducer(stateRef.current, action);
    rawDispatch(action);
  }, []);

  // A project check the Viewer before Reopen started never reached this one: run it again.
  useEffect(() => {
    for (const tab of restoredRef.current.session?.tabs ?? []) {
      if (!tab.resolved && tab.projectRoot === null && !tab.checkFailed) void runViewerPathCheck(tab.path, checkPathRef.current, dispatch);
    }
  }, [dispatch]);

  const session = state.session;
  const activeTab = viewerActiveTab(session);
  const activePlace = viewerActivePlace(session);

  // Load the active document (and reload it after a save or a mode change).
  useEffect(() => {
    if (!activeTab || !viewerTabNeedsLoad(activeTab)) return;
    const seq = ++loadSeqRef.current;
    const { key, path, mode } = activeTab;
    dispatch({ type: "docLoading", key, seq });
    api.open(path, mode, false)
      .then((doc) => dispatch({ type: "docLoaded", key, seq, doc }))
      .catch((error) => dispatch({ type: "docFailed", key, seq, error: viewerErrorText(error) }));
  }, [activeTab, api, dispatch]);

  const loadListing = useCallback((placeKey: string, root: string, relativePath: string) => {
    const key = listingKey(placeKey, relativePath);
    const current = stateRef.current.session?.listings[key];
    if (current && current.status !== "error") return;
    dispatch({ type: "listingLoading", placeKey, relativePath });
    api.listFolder(root, relativePath || null)
      .then((listing) => {
        dispatch({ type: "listingLoaded", placeKey, relativePath, listing });
        const place = stateRef.current.session?.places.find((candidate) => candidate.key === placeKey);
        if (!relativePath && place && !place.startingFileChosen) {
          dispatch({ type: "startingFileChosen", placeKey });
          const starting = viewerStartingFile(listing.entries);
          const nobodyChoseYet = stateRef.current.session?.activePlaceKey === placeKey && stateRef.current.session.activeKey === null;
          if (starting && nobodyChoseYet) {
            dispatch(viewerInnerOpenAction(starting.path, place.root, "folder", null));
            void runViewerPathCheck(starting.path, checkPathRef.current, dispatch);
          }
        }
      })
      .catch((error) => dispatch({ type: "listingFailed", placeKey, relativePath, error: viewerErrorText(error) }));
  }, [api, dispatch]);

  // The active place's top level is listed on request, one level only.
  useEffect(() => {
    if (!activePlace) return;
    loadListing(activePlace.key, activePlace.root, "");
  }, [activePlace, loadListing]);

  const openFromWindows = useCallback<StandaloneSessionHandle["openFromWindows"]>((request) => {
    const mode: ViewerMode | undefined = request.mode === undefined ? undefined : request.mode === "rendered" ? "rendered" : "source";
    dispatch({ type: "openFile", path: request.path, resolved: request.resolved, firstFrame: request.firstFrame ?? null, seq: request.seq, focus: request.focus, mode });
  }, [dispatch]);

  const openFolderFromWindows = useCallback((root: string, seq?: number) => {
    dispatch({ type: "openFolder", root, seq });
  }, [dispatch]);

  const openFile = useCallback((path: string, placeRoot?: string | null, fragment?: string | null) => {
    const place = placeRoot ? stateRef.current.session?.places.find((candidate) => candidate.key === viewerPathKey(placeRoot)) : null;
    const open = viewerTabFor(stateRef.current.session, path);
    const alreadyChecked = Boolean(open && (open.resolved || open.projectRoot !== null));
    dispatch(viewerInnerOpenAction(path, placeRoot, place?.kind, fragment ?? null));
    if (!alreadyChecked) void runViewerPathCheck(path, checkPathRef.current, dispatch);
  }, [dispatch]);

  const markResolved = useCallback((path?: string) => dispatch({ type: "markResolved", path }), [dispatch]);
  const markListUnavailable = useCallback(() => dispatch({ type: "listUnavailable" }), [dispatch]);
  const markCheckFailed = useCallback((path: string) => dispatch({ type: "checkFailed", path }), [dispatch]);

  const handOff = useCallback((path: string, handOffOptions?: { discardChanges?: boolean }) => {
    const mode = viewerTabMode(stateRef.current, path);
    if (mode !== null) dispatch({ type: "handOff", path, discardChanges: handOffOptions?.discardChanges });
    return mode;
  }, [dispatch]);

  const hasUnsavedChanges = useCallback((path: string) => viewerHasUnsavedChanges(stateRef.current, path), []);

  const isOpenInViewer = useCallback((path: string) => {
    // Another spelling of a file already open counts as open: it is that tab.
    return viewerTabFor(stateRef.current.session, path) !== null;
  }, []);

  const expand = useCallback((placeKey: string, relativePath: string) => {
    const place = stateRef.current.session?.places.find((candidate) => candidate.key === placeKey);
    if (!place) return;
    const key = listingKey(placeKey, relativePath);
    // "Try again" on a folder that couldn't be read reads it again without folding it.
    if (stateRef.current.session?.listings[key]?.status === "error") {
      loadListing(placeKey, place.root, relativePath);
      return;
    }
    const willExpand = !stateRef.current.session?.expanded[key];
    dispatch({ type: "toggleExpanded", placeKey, relativePath });
    if (willExpand) loadListing(placeKey, place.root, relativePath);
  }, [dispatch, loadListing]);

  const exit = useCallback(() => dispatch({ type: "exit" }), [dispatch]);

  const dirtyCount = viewerDirtyCount(state);
  const unkeptCount = viewerUnkeptCount(state);
  const unkeptNamesKey = JSON.stringify(viewerUnkeptNames(state));
  // A new array only when the names change, so the handle stays stable while typing.
  const unkeptNames = useMemo(() => JSON.parse(unkeptNamesKey) as string[], [unkeptNamesKey]);
  return useMemo(() => ({
    session,
    dirtyCount,
    unkeptCount,
    unkeptNames,
    dispatch,
    openFromWindows,
    openFolderFromWindows,
    openFile,
    markResolved,
    markListUnavailable,
    markCheckFailed,
    handOff,
    isOpenInViewer,
    hasUnsavedChanges,
    expand,
    exit,
    stateRef
  }), [dirtyCount, unkeptCount, unkeptNames, dispatch, exit, expand, handOff, hasUnsavedChanges, isOpenInViewer, markCheckFailed, markListUnavailable, markResolved, openFile, openFolderFromWindows, openFromWindows, session]);
}
