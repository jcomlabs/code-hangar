import { FileDiff, FolderArchive, FolderOpen, History, RotateCcw, Trash2 } from "lucide-react";
import { memo, useCallback, useEffect, useRef, useState } from "react";

import { beginFileWrite } from "../editLifecycle";
import { viewerErrorText, type StandaloneApi } from "../standalone/standaloneApi";
import { viewerApi as defaultApi } from "../standalone/standaloneEditApi";
import { viewerParentFolder } from "../standalone/standaloneRouting";
import type { StandaloneOldCopy, StandaloneOldCopyLocation, StandaloneSaveResult, StandaloneVersion } from "../standalone/standaloneTypes";
import { runViewerPutBackFlow } from "../standalone/viewerEditorHold";
import type { EditSnapshotComparison } from "../types";
import { displayLocalPath, formatBytes } from "../ui";
import { VersionCompareDialog } from "./project-center/ChangeReviewDialog";

/** `notas.md` → `notas.old.md` (depth 2: `notas.old.old.md`), the way Code Hangar names the old copies it keeps of a file. */
function oldCopyName(name: string, depth = 1): string {
  const dot = name.lastIndexOf(".");
  const olds = ".old".repeat(depth);
  return dot > 0 ? `${name.slice(0, dot)}${olds}${name.slice(dot)}` : `${name}${olds}`;
}

export function viewerOldCopiesEmpty(name: string): string {
  return `No old copies yet. Each save keeps the text from before as an old copy, like ${oldCopyName(name)}.`;
}

/** Where one chain of old copies is, said every time the list is shown. */
export function viewerOldCopiesWhere(name: string, folder: string, location: StandaloneOldCopyLocation = "nextToFile"): string {
  const order = `${oldCopyName(name)} is the newest, ${oldCopyName(name, 2)} the one before, and so on.`;
  if (location === "appFolder") {
    return `Kept in Code Hangar's old copies folder, not in yours, so AI tools don't read them as current: ${order} Delete them there when you no longer need them.`;
  }
  if (location === "appFolderEarlier") {
    return `Kept in Code Hangar's old copies folder by an earlier version, before it told drives apart: ${order} If another drive used the same letter, some of these may be from that drive's file, so compare before putting one back.`;
  }
  return `They sit next to ${name} in ${displayLocalPath(folder)}: ${order} They're your files: delete them in File Explorer when you no longer need them.`;
}

export function viewerOldCopyPutBackQuestion(copy: string, name: string): string {
  // Bound to the file as it was shown: if another app changed it since,
  // nothing is put back and the person is asked to reload.
  return `Put the text of ${copy} back into ${name}? The text ${name} has now is kept as a new old copy first.`;
}

/** A version an older Code Hangar kept in its own data folder. */
export function viewerVersionLabel(reason: string): string {
  return reason === "before_put_back" ? "Before putting back an earlier version" : "Before a text edit";
}

export function viewerPutBackQuestion(name: string): string {
  return `Put back this version of ${name}? The text ${name} has now is kept as a new old copy first.`;
}

export const VIEWER_VERSION_DELETE_QUESTION = "Delete this previous version? It can't be brought back.";

/** Said when the file shown isn't its current text any more, so nothing is put back over another app's change. */
export const VIEWER_PUT_BACK_NEEDS_RELOAD = "Not put back: Code Hangar hasn't read this file's current text. Reload it, then try again. Nothing was changed.";

function localTime(value: string | null | undefined): string {
  if (!value) return "";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString();
}

type Confirm = (message: string, options?: { confirmLabel?: string; cancelLabel?: string; tone?: "primary" | "danger" }) => Promise<boolean>;

/**
 * The previous texts of one file outside your projects: the old copies each
 * save keeps (`notas.old.md`, `notas.old.old.md`, …) in Code Hangar's own old
 * copies folder, or next to the file when the person asked for that (or an
 * earlier version put them there), and any versions an older Code Hangar kept
 * in its own data folder.
 */
export const StandalonePreviousVersions = memo(function StandalonePreviousVersions({
  path,
  name,
  revision,
  expectedHash,
  canPutBack,
  putBackBlockedReason,
  requestConfirm,
  onPutBackStart,
  onRestored,
  setStatusText,
  api = defaultApi,
  initialVersions,
  initialOldCopies
}: {
  path: string;
  name: string;
  /** Changes after every save, undo or put back, so the list reloads. */
  revision: number;
  /**
   * blake3 of the file as it is shown. Put back binds to it, so a change made
   * in another app since is never replaced without the person seeing it.
   */
  expectedHash?: string | null;
  canPutBack: boolean;
  putBackBlockedReason?: string | null;
  requestConfirm: Confirm;
  /**
   * Called as a put back begins (before its question): the editor of this file
   * is held read-only until the returned release runs, once the put back
   * settled, so nothing typed meanwhile is dropped by it.
   */
  onPutBackStart?: () => () => void;
  onRestored: (result: StandaloneSaveResult) => void;
  setStatusText: (value: string) => void;
  api?: StandaloneApi;
  /** For tests and first paint: versions an older Code Hangar kept, already read. */
  initialVersions?: StandaloneVersion[];
  /** For tests and first paint: the old copies, already read. */
  initialOldCopies?: StandaloneOldCopy[];
}) {
  const [copies, setCopies] = useState<StandaloneOldCopy[] | null>(initialOldCopies ?? (initialVersions ? [] : null));
  const [versions, setVersions] = useState<StandaloneVersion[] | null>(initialVersions ?? (initialOldCopies ? [] : null));
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [comparison, setComparison] = useState<{ comparison: EditSnapshotComparison; label: string } | null>(null);
  const requestRef = useRef(0);
  const initial = initialVersions !== undefined || initialOldCopies !== undefined;

  const load = useCallback(() => {
    const request = ++requestRef.current;
    Promise.all([api.oldCopies(path), api.versions(path)])
      .then(([nextCopies, nextVersions]) => {
        if (request !== requestRef.current) return;
        setCopies(nextCopies);
        setVersions(nextVersions);
        setError(null);
      })
      .catch((failure) => { if (request === requestRef.current) setError(viewerErrorText(failure)); });
  }, [api, path]);

  useEffect(() => {
    if (initial && revision === 0) return;
    load();
    return () => { requestRef.current += 1; };
  }, [initial, load, revision]);

  async function showComparison(run: () => Promise<EditSnapshotComparison>, label: string) {
    setBusy(true);
    try {
      setComparison({ comparison: await run(), label });
    } catch (failure) {
      setStatusText(viewerErrorText(failure));
    } finally {
      setBusy(false);
    }
  }

  async function putBackWith(question: string, run: (expectedHash: string) => Promise<StandaloneSaveResult>, done: string) {
    if (!canPutBack) {
      if (putBackBlockedReason) setStatusText(putBackBlockedReason);
      return;
    }
    // The file as it is shown, never as it is read again now (V7): if another
    // app changed it since, the backend refuses and nothing is replaced.
    if (!expectedHash) {
      setStatusText(VIEWER_PUT_BACK_NEEDS_RELOAD);
      return;
    }
    // The Viewer holds the file's editor from the question to the end and
    // remembers what it held (onPutBackStart); onRestored runs while it is held.
    await runViewerPutBackFlow({
      hold: () => onPutBackStart?.() ?? (() => undefined),
      currentDraft: () => undefined,
      confirm: () => requestConfirm(question, { confirmLabel: "Put back", cancelLabel: "Cancel" }),
      putBack: async () => {
        setBusy(true);
        // A write to the file holds off closing Code Hangar (tray Exit included) until it ends.
        let releaseWrite: (() => void) | undefined;
        try {
          releaseWrite = beginFileWrite(`Putting back an earlier version of ${path.split(/[\\/]/).pop() || path}`);
          return await run(expectedHash);
        } finally {
          releaseWrite?.();
          setBusy(false);
        }
      },
      settle: (outcome) => {
        if (outcome.status === "failed") setStatusText(viewerErrorText(outcome.error));
        if (outcome.status !== "restored") return;
        setStatusText(outcome.result.message || done);
        onRestored(outcome.result);
        load();
      }
    });
  }

  async function removeVersion(version: StandaloneVersion) {
    if (!await requestConfirm(VIEWER_VERSION_DELETE_QUESTION, { confirmLabel: "Delete", cancelLabel: "Cancel", tone: "danger" })) return;
    setBusy(true);
    try {
      await api.versionDelete(path, version.id);
      setStatusText("Previous version deleted. The file itself wasn't changed.");
      load();
    } catch (failure) {
      setStatusText(viewerErrorText(failure));
    } finally {
      setBusy(false);
    }
  }

  async function openOldCopiesFolder() {
    try {
      await api.oldCopiesFolderOpen(path);
    } catch (failure) {
      setStatusText(viewerErrorText(failure));
    }
  }

  const blocked = putBackBlockedReason ?? "Turn on editing for this file to put a copy back.";
  const folder = viewerParentFolder(path);
  // An older backend lists no location: it kept every copy next to the file.
  const inAppFolder = (copies ?? []).filter((copy) => copy.location === "appFolder");
  // Kept by an earlier version by drive letter: may be another drive's (F9).
  const inEarlierAppFolder = (copies ?? []).filter((copy) => copy.location === "appFolderEarlier");
  const besideFile = (copies ?? []).filter((copy) => copy.location !== "appFolder" && copy.location !== "appFolderEarlier");

  const copyRows = (list: StandaloneOldCopy[]) => (
    <ul className="viewer-versions-list">
      {list.map((copy) => {
        const usable = Boolean(copy.blake3);
        const location = copy.location ?? "nextToFile";
        return (
          <li key={copy.path}>
            <span className="viewer-versions-label">
              <strong title={displayLocalPath(copy.path)}>{copy.name}</strong>
              <small>{copy.depth === 1 ? "Newest old copy" : `Old copy ${copy.depth}`}{copy.modifiedAt ? ` · ${localTime(copy.modifiedAt)}` : ""} · {formatBytes(copy.bytes)}</small>
            </span>
            <span className="viewer-versions-actions">
              <button type="button" disabled={busy || !usable} onClick={() => void showComparison(() => api.oldCopyCompare(path, copy.depth, copy.blake3 as string, location), copy.name)} data-help={usable ? `Compare ${copy.name} with the file now. Nothing changes.` : "This copy is longer than Code Hangar can edit here (2 MB)."}><FileDiff size={14} /> Compare</button>
              <button type="button" disabled={busy || !canPutBack || !usable} onClick={() => void putBackWith(viewerOldCopyPutBackQuestion(copy.name, name), (expected) => api.oldCopyRestore(path, copy.depth, copy.blake3 as string, expected, location), `Put the text of ${copy.name} back. The text it replaced is kept as a new old copy.`)} data-help={!usable ? "This copy is longer than Code Hangar can edit here (2 MB)." : canPutBack ? `Put the text of ${copy.name} back into ${name}. Code Hangar asks first, and the current text is kept as a new old copy.` : blocked}><RotateCcw size={14} /> Put back</button>
            </span>
          </li>
        );
      })}
    </ul>
  );

  return (
    <section className="viewer-versions" aria-label="Previous versions">
      <header><strong><History size={15} /> Previous versions</strong></header>
      {error ? <p className="viewer-versions-note" role="status">{error}</p> : null}
      {copies === null && !error ? <p className="viewer-versions-note muted">Looking for old copies…</p> : null}
      {copies && copies.length === 0 ? <p className="viewer-versions-note muted">{viewerOldCopiesEmpty(name)}</p> : null}
      {inAppFolder.length > 0 ? (
        <>
          <p className="viewer-versions-note muted"><FolderArchive size={13} /> {viewerOldCopiesWhere(name, folder, "appFolder")}</p>
          <p className="viewer-versions-note">
            <button type="button" className="toolbar-button" onClick={() => void openOldCopiesFolder()} data-help="Open this file's old copies in File Explorer. They're in Code Hangar's own folder, not in yours.">
              <FolderOpen size={14} /> Open the old copies folder
            </button>
          </p>
          {copyRows(inAppFolder)}
        </>
      ) : null}
      {inEarlierAppFolder.length > 0 ? (
        <>
          <p className="viewer-versions-note muted"><FolderArchive size={13} /> {viewerOldCopiesWhere(name, folder, "appFolderEarlier")}</p>
          {inAppFolder.length === 0 ? (
            <p className="viewer-versions-note">
              <button type="button" className="toolbar-button" onClick={() => void openOldCopiesFolder()} data-help="Open this file's old copies in File Explorer. They're in Code Hangar's own folder, not in yours.">
                <FolderOpen size={14} /> Open the old copies folder
              </button>
            </p>
          ) : null}
          {copyRows(inEarlierAppFolder)}
        </>
      ) : null}
      {besideFile.length > 0 ? (
        <>
          <p className="viewer-versions-note muted"><FolderOpen size={13} /> {viewerOldCopiesWhere(name, folder, "nextToFile")}</p>
          {copyRows(besideFile)}
        </>
      ) : null}
      {versions && versions.length > 0 ? (
        <>
          <p className="viewer-versions-note muted">Kept in Code Hangar's data folder by an older version of Code Hangar:</p>
          <ul className="viewer-versions-list">
            {versions.map((version) => (
              <li key={version.id}>
                <span className="viewer-versions-label">
                  <strong>{viewerVersionLabel(version.reason)}</strong>
                  <small>{localTime(version.createdAt)} · {formatBytes(version.bytes)}</small>
                </span>
                <span className="viewer-versions-actions">
                  <button type="button" disabled={busy} onClick={() => void showComparison(() => api.versionCompare(path, version.id), `${viewerVersionLabel(version.reason)} · ${localTime(version.createdAt)}`)} data-help="Compare this version with the file now. Nothing changes."><FileDiff size={14} /> Compare</button>
                  <button type="button" disabled={busy || !canPutBack} onClick={() => void putBackWith(viewerPutBackQuestion(name), (expected) => api.versionRestore(path, version.id, expected), `Put back an earlier version of ${name}. The text it replaced is kept as a new old copy.`)} data-help={canPutBack ? "Put this version back in the file. Code Hangar asks first, and the current text is kept as a new old copy." : blocked}><RotateCcw size={14} /> Put back</button>
                  <button type="button" disabled={busy} onClick={() => void removeVersion(version)} data-help="Delete this previous version from Code Hangar's data folder. Code Hangar asks first. The file itself stays as it is."><Trash2 size={14} /> Delete</button>
                </span>
              </li>
            ))}
          </ul>
        </>
      ) : null}
      {comparison ? (
        <VersionCompareDialog comparison={comparison.comparison} versionLabel={comparison.label} onClose={() => setComparison(null)} />
      ) : null}
    </section>
  );
});
