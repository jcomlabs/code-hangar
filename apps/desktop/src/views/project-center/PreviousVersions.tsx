import { ChevronDown, ChevronUp, FileDiff, History, LockKeyhole, RotateCcw } from "lucide-react";
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

import { api } from "../../api";
import { SHOW_PREVIOUS_VERSIONS_EVENT, takeShowPreviousVersions } from "../../aiAppShows";
import { beginFileWrite, fileNameForWrite } from "../../editLifecycle";
import { createAsyncViewScope } from "../../asyncViewScope";
import { backendErrorLine, savedDespiteError } from "../../backendMessage";
import { ConceptHelp } from "../../BeginnerHelp";
import type { EditSnapshotComparison, EditSnapshotSummary } from "../../types";
import { VersionCompareDialog } from "./ChangeReviewDialog";
import { useInlineConfirmFocus } from "../../useInlineConfirmFocus";

/** Each previous version is the file as it was just before a save, so its name
 * says which kind of save replaced it. */
export function snapshotOriginLabel(origin: string): string {
  switch (origin) {
    case "manual": return "Before a text edit";
    case "value": return "Before a value change";
    case "ai_suggestion": return "Before an AI suggestion";
    case "ai_session": return "Before AI changes";
    case "restore": return "Before a restore";
    case "ai_app": return "Before an AI app's change";
    default: return "Before a saved change";
  }
}

/** Shown where versions can be compared but not restored. When editing is
 * already on, it points to Edit text instead of asking to turn editing on. */
export function RestoreElsewhereHint({ editingOn = false, onRequestEditing }: { editingOn?: boolean; onRequestEditing?: () => void }) {
  const label = editingOn ? "open Edit text" : "turn on editing";
  return (
    <p className="previous-version-restore-hint">
      <LockKeyhole size={13} aria-hidden="true" /> You can compare these here. To restore one,{" "}
      {onRequestEditing ? (
        <button className="inline-link" type="button" data-help={editingOn ? "Open Edit text for this file, where each version has a restore button. Editing is already on." : "Turn on editing for this project, then open Edit text, where each version has a restore button."} onClick={onRequestEditing}>{label}</button>
      ) : label}.
    </p>
  );
}

/** How many versions one read of the list asks for. A file keeps every
 * previous version (no limit), so older ones load a page at a time. */
export const PREVIOUS_VERSIONS_PAGE = 100;
/** Past this many versions of one file, suggest cleaning up in Settings
 * . Nothing is deleted by itself. */
export const PREVIOUS_VERSIONS_HINT_AT = 20;

/** The gentle clean-up suggestion under a file's list, or null. */
export function previousVersionsCleanupHint(loadedCount: number, moreToLoad: boolean): string | null {
  if (loadedCount <= PREVIOUS_VERSIONS_HINT_AT && !moreToLoad) return null;
  return `This file has more than ${PREVIOUS_VERSIONS_HINT_AT} previous versions. Code Hangar keeps them all. To free space, you can delete older ones in Settings › Project folders.`;
}

/** The count next to "Previous versions". */
export function previousVersionsCountLabel(loading: boolean, loadedCount: number, moreToLoad: boolean): string {
  if (loading && loadedCount === 0) return "Loading…";
  if (loadedCount === 0) return "None yet";
  return moreToLoad ? `${loadedCount.toLocaleString()}+ saved` : `${loadedCount.toLocaleString()} saved`;
}

/** Previous versions appear on a file only once it has at least one saved.
 * An open comparison stays on screen even if the list reloads empty. */
export function previousVersionsVisible(versionCount: number, comparisonOpen: boolean, loadFailed = false): boolean {
  return versionCount > 0 || comparisonOpen || loadFailed;
}

function localTime(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString();
}

interface PreviousVersionsProps {
  nodeId: number;
  saving?: boolean;
  onFileMutated: (nodeId: number) => void | Promise<void>;
  setStatusText: (value: string) => void;
  /** Resolves false when the person cancels the confirmation: nothing changed, and nothing is reported. */
  onUndoAiSession?: (nodeId: number, sessionId: string) => Promise<boolean | void>;
  /** False where versions can be compared, not restored (reading, not Edit text). */
  allowRestore?: boolean;
  /** Editing is on for this project, so the restore hint points to Edit text. */
  editingOn?: boolean;
  /** Offered while restoring is off: opens Edit text, turning editing on first if needed. */
  onRequestEditing?: () => void;
}

export const PreviousVersions = memo(function PreviousVersions(props: PreviousVersionsProps) {
  // A different file must never render even one frame of the old restore UI.
  return <PreviousVersionsForFile key={props.nodeId} {...props} />;
});

function PreviousVersionsForFile({ nodeId, saving = false, onFileMutated, setStatusText, onUndoAiSession, allowRestore = true, editingOn = false, onRequestEditing }: PreviousVersionsProps) {
  const [scope] = useState(createAsyncViewScope);
  useLayoutEffect(() => scope.activate(), [scope]);
  const [versions, setVersions] = useState<EditSnapshotSummary[]>([]);
  const [moreToLoad, setMoreToLoad] = useState(false);
  // Unfolded when an AI app showed the person this file's old copies (show_old_copies).
  const [expanded, setExpanded] = useState(() => takeShowPreviousVersions(nodeId));
  useEffect(() => {
    const show = (event: Event) => {
      if ((event as CustomEvent<number>).detail === nodeId && takeShowPreviousVersions(nodeId)) setExpanded(true);
    };
    window.addEventListener(SHOW_PREVIOUS_VERSIONS_EVENT, show);
    return () => window.removeEventListener(SHOW_PREVIOUS_VERSIONS_EVENT, show);
  }, [nodeId]);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [restoringId, setRestoringId] = useState<number | null>(null);
  const [confirmSessionId, setConfirmSessionId] = useState<string | null>(null);
  const [undoingSessionId, setUndoingSessionId] = useState<string | null>(null);
  const [comparingId, setComparingId] = useState<number | null>(null);
  const [comparison, setComparison] = useState<{ result: EditSnapshotComparison; label: string; restoreId?: number; opener: HTMLButtonElement } | null>(null);
  // Keyboard focus (UI-7): opening "Undo this AI change?" focuses Cancel; Cancel
  // or Escape goes back to Undo AI change; after an undo, that row's Compare,
  // then the Previous versions button (the list reloads, so buttons may be off).
  const toggleRef = useRef<HTMLButtonElement>(null);
  const undoConfirm = useInlineConfirmFocus(
    confirmSessionId === null ? null : `undo:${confirmSessionId}`,
    (triggerFor, closedKey) => [triggerFor(closedKey.replace(/^undo:/, "compare:")), toggleRef.current]
  );
  const cancelUndo = () => {
    undoConfirm.markCancelled();
    setConfirmSessionId(null);
  };

  const load = useCallback(async () => {
    const request = scope.begin("load");
    if (!request) return;
    setLoading(true);
    try {
      const result = await api.editSnapshotsForNode(nodeId, PREVIOUS_VERSIONS_PAGE);
      if (!request.current()) return;
      setLoadError(null);
      setVersions(result.filter((version) => version.nodeId === nodeId));
      setMoreToLoad(result.length >= PREVIOUS_VERSIONS_PAGE);
    } catch (error) {
      if (!request.current()) return;
      setLoadError(`Couldn't load previous versions: ${error instanceof Error ? error.message : String(error)}`);
    } finally {
      if (request.current()) setLoading(false);
      request.finish();
    }
  }, [nodeId, scope]);

  useEffect(() => {
    if (!saving) void load();
  }, [load, saving]);

  /** The next page of older versions, after the oldest one shown. */
  async function loadOlder() {
    const oldest = versions[versions.length - 1];
    if (!oldest || !moreToLoad) return;
    const request = scope.begin("load");
    if (!request) return;
    setLoading(true);
    try {
      const result = await api.editSnapshotsForNode(nodeId, PREVIOUS_VERSIONS_PAGE, oldest.id);
      if (!request.current()) return;
      const older = result.filter((version) => version.nodeId === nodeId && version.id < oldest.id);
      setVersions((current) => [...current, ...older.filter((version) => !current.some((known) => known.id === version.id))]);
      setMoreToLoad(result.length >= PREVIOUS_VERSIONS_PAGE);
    } catch (error) {
      if (!request.current()) return;
      setStatusText(`Couldn't load older previous versions: ${error instanceof Error ? error.message : String(error)}`);
    } finally {
      if (request.current()) setLoading(false);
      request.finish();
    }
  }

  /** After a write that reported a problem: re-read the file and this list. A
   * failure here changes nothing on disk, so the caller's message still stands. */
  async function showFileAfterWrite() {
    try {
      await onFileMutated(nodeId);
      await load();
    } catch {
      // The status line already says what happened to the file.
    }
  }

  async function restore(snapshotId: number) {
    if (!allowRestore || saving || comparison?.restoreId !== snapshotId || comparison.result.nodeId !== nodeId) return;
    const request = scope.begin("action", true);
    if (!request) return;
    setRestoringId(snapshotId);
    let releaseWrite: (() => void) | undefined;
    try {
      releaseWrite = beginFileWrite(`Putting back an earlier version of ${fileNameForWrite(versions[0]?.path)}`);
      const result = await api.editSnapshotRestore(snapshotId, comparison.result.currentHash);
      if (!request.current()) return;
      setComparison(null);
      await onFileMutated(result.nodeId);
      if (!request.current()) return;
      await load();
      if (!request.current()) return;
      setStatusText(result.message);
    } catch (error) {
      if (!request.current()) return;
      // "The file was saved, but …" arrives after the file was replaced, so it is
      // never read as "Couldn't restore", and the view shows what is on disk now.
      setComparison(null);
      if (savedDespiteError(error)) {
        await showFileAfterWrite();
        if (!request.current()) return;
      }
      setStatusText(backendErrorLine(error, "restore this version"));
    } finally {
      releaseWrite?.();
      if (request.current()) setRestoringId(null);
      request.finish();
    }
  }

  async function undoSession(sessionId: string) {
    if (!allowRestore || saving || !onUndoAiSession || confirmSessionId !== sessionId || !versions.some((version) => version.sessionId === sessionId)) return;
    const request = scope.begin("action", true);
    if (!request) return;
    setUndoingSessionId(sessionId);
    let releaseWrite: (() => void) | undefined;
    try {
      releaseWrite = beginFileWrite(`Undoing an AI change to ${fileNameForWrite(versions[0]?.path)}`);
      const undone = await onUndoAiSession(nodeId, sessionId);
      if (!request.current()) return;
      // Cancel in the second question is a cancel too: focus goes back to Undo AI change.
      if (undone === false) undoConfirm.markCancelled();
      setConfirmSessionId(null);
      // A cancelled confirmation changed nothing, so there is nothing to reload or report.
      if (undone !== false) await load();
    } catch (error) {
      if (!request.current()) return;
      if (savedDespiteError(error)) {
        setConfirmSessionId(null);
        await showFileAfterWrite();
        if (!request.current()) return;
      }
      setStatusText(backendErrorLine(error, "undo this AI change"));
    } finally {
      releaseWrite?.();
      if (request.current()) setUndoingSessionId(null);
      request.finish();
    }
  }

  async function compare(version: EditSnapshotSummary, opener: HTMLButtonElement, forRestore = false) {
    if (saving || version.nodeId !== nodeId || (forRestore && !allowRestore)) return;
    const request = scope.begin("action", true);
    if (!request) return;
    setComparingId(version.id);
    try {
      const result = await api.editSnapshotCompare(version.id);
      if (!request.current()) return;
      if (result.nodeId !== nodeId || result.snapshotId !== version.id) throw new Error("That comparison is for a different file or version. Open Previous versions again and retry.");
      if (forRestore && !result.currentHash) throw new Error("Couldn’t verify the current file. Compare again before restoring.");
      setComparison({
        result,
        label: `${snapshotOriginLabel(version.origin)} · ${localTime(version.createdAt)}`,
        opener,
        restoreId: forRestore ? version.id : undefined
      });
    } catch (error) {
      if (!request.current()) return;
      setStatusText(`Couldn't compare: ${error instanceof Error ? error.message : String(error)}`);
    } finally {
      if (request.current()) setComparingId(null);
      request.finish();
    }
  }

  const actionBusy = saving || loading || restoringId !== null || undoingSessionId !== null || comparingId !== null;
  const cleanupHint = previousVersionsCleanupHint(versions.length, moreToLoad);
  // Nothing saved yet (or still looking): show nothing rather than an empty list.
  if (!previousVersionsVisible(versions.length, comparison !== null, Boolean(loadError))) return null;
  return (
    <section className="previous-versions" aria-label="Previous versions of this file">
      <div className="inline-disclosure-heading">
        <button
          ref={toggleRef}
          className="previous-versions-toggle"
          type="button"
          aria-expanded={loadError ? undefined : expanded}
          data-help={loadError ? "Try reading the saved versions of this file again." : "Show the versions Code Hangar saved before each change to this file. Opening the list changes nothing."}
          disabled={Boolean(loadError) && loading}
          onClick={() => {
            if (loadError) {
              setExpanded(true);
              void load();
            } else {
              setExpanded((value) => !value);
            }
          }}
        >
          <History size={15} />
          <span>{loadError ? "Retry previous versions" : "Previous versions"}</span>
          {loadError ? null : <small>{previousVersionsCountLabel(loading, versions.length, moreToLoad)}</small>}
          {expanded ? <ChevronUp size={15} /> : <ChevronDown size={15} />}
        </button>
        <ConceptHelp concept="versions" />
      </div>
      {loadError ? <p role="alert">{loadError}</p> : null}
      {expanded ? (
        <div className="previous-version-list">
          {versions.length === 0 && !loading && !loadError ? <p>No previous versions yet. Code Hangar saves one each time you save a change to this file.</p> : null}
          {!allowRestore && versions.length > 0 ? <RestoreElsewhereHint editingOn={editingOn} onRequestEditing={onRequestEditing} /> : null}
          {versions.map((version, index) => (
            <div className="previous-version-row" key={version.id}>
              <div>
                <strong>{snapshotOriginLabel(version.origin)}</strong>
                <span>{localTime(version.createdAt)}</span>
                {version.restoredAt ? <small>Restored {localTime(version.restoredAt)}</small> : null}
                {version.sessionId ? <small>AI change {version.sessionId.slice(-8)}</small> : null}
              </div>
              <div className="previous-version-actions">
              <button type="button" ref={version.sessionId && versions.findIndex((item) => item.sessionId === version.sessionId) === index ? undoConfirm.triggerRef(`compare:${version.sessionId}`) : undefined} data-help="Compare this version with the file now. Comparing changes nothing." onClick={(event) => void compare(version, event.currentTarget)} disabled={actionBusy}>
                {comparingId === version.id ? <RotateCcw className="spin" size={15} /> : <FileDiff size={15} />} {comparingId === version.id ? "Comparing…" : "Compare"}
              </button>
              {allowRestore && onUndoAiSession && version.sessionId && versions.findIndex((item) => item.sessionId === version.sessionId) === index ? (
                confirmSessionId === version.sessionId ? (
                  <div className="previous-version-confirm" role="group" aria-label="Undo this AI change" onKeyDown={undoConfirm.onConfirmKeyDown(cancelUndo, actionBusy)}>
                    <span>Undo this AI change?</span>
                    <button type="button" autoFocus data-help="Keep the file as it is. Nothing changes." onClick={cancelUndo} disabled={actionBusy}>Cancel</button>
                    <button type="button" className="primary-button" data-help="Put back the version from before this AI change. Code Hangar asks once more and checks the file first." onClick={() => void undoSession(version.sessionId!)} disabled={actionBusy}>
                      {undoingSessionId === version.sessionId ? "Undoing…" : "Undo AI change"}
                    </button>
                  </div>
                ) : (
                  <button type="button" ref={undoConfirm.triggerRef(`undo:${version.sessionId}`)} data-help="Put back the version from before this AI change. You confirm first." onClick={() => setConfirmSessionId(version.sessionId!)} disabled={actionBusy}>
                    <RotateCcw size={15} /> Undo AI change
                  </button>
                )
              ) : null}
              {allowRestore ? (
                <button className="icon-button" type="button" aria-label={`Review and restore version from ${localTime(version.createdAt)}`} data-help="Compare this version with the file now, then restore it if you choose. Code Hangar saves the current version first." onClick={(event) => void compare(version, event.currentTarget, true)} disabled={actionBusy}>
                  <RotateCcw size={15} />
                </button>
              ) : null}
              </div>
            </div>
          ))}
          {moreToLoad ? (
            <button type="button" className="previous-versions-more" data-help="Show the next older versions of this file. Showing them changes nothing." onClick={() => void loadOlder()} disabled={actionBusy}>
              {loading ? "Loading…" : "Show older versions"}
            </button>
          ) : null}
          {cleanupHint ? <p className="muted previous-versions-cleanup-hint">{cleanupHint}</p> : null}
        </div>
      ) : null}
      {comparison ? (
        <VersionCompareDialog
          comparison={comparison.result}
          versionLabel={comparison.label}
          returnFocus={comparison.opener}
          restoring={saving || comparison.restoreId === restoringId}
          onClose={() => setComparison(null)}
          onRestore={comparison.restoreId == null ? undefined : () => restore(comparison.restoreId!)}
        />
      ) : null}
    </section>
  );
}
