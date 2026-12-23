import { FolderOpen, FolderPlus, X } from "lucide-react";
import { useEffect, useState } from "react";

import { standaloneApi as defaultApi, viewerErrorText, type StandaloneReadApi } from "../standalone/standaloneApi";
import { viewerFileName, viewerPathFoldKey } from "../standalone/standaloneRouting";
import type { StandaloneProjectSuggestion } from "../standalone/standaloneTypes";
import { displayLocalPath } from "../ui";
import { useDialogFocusTrap } from "../useDialogFocusTrap";

export const VIEWER_ADD_BLOCKED_BY_DRAFTS = "Save or discard your changes in Viewer first. Nothing was added.";

export function viewerSuggestionBody(folder: string): string {
  return `Code Hangar suggests ${displayLocalPath(folder)}, the nearest folder that looks like a project. It adds it to your list and scans it. Scanning only reads your files.`;
}

export function viewerBroadFolderBody(file: string, folder: string): string {
  return `${viewerFileName(file)} sits directly in ${displayLocalPath(folder)}, which holds too many unrelated files to add as one project. Choose a smaller folder that contains it.`;
}

/** A chosen folder must contain what was opened, or be it. */
export function viewerFolderContains(folder: string, target: string): boolean {
  // Letter case aside, as before: a wrong yes only offers a folder to add, and
  // the person confirms it; it never shows or edits another file.
  const folderKey = viewerPathFoldKey(folder);
  const targetKey = viewerPathFoldKey(target);
  return targetKey === folderKey || targetKey.startsWith(`${folderKey.replace(/\/$/, "")}/`);
}

/** Adding a Viewer folder to your projects is the only way the Viewer leads to a scan, and it always asks. */
export function StandaloneAddToProjectsDialog({
  path,
  onCancel,
  onAdd,
  api = defaultApi,
  initialSuggestion
}: {
  /** The file or folder that was opened in Viewer. */
  path: string;
  onCancel: () => void;
  onAdd: (folder: string) => void;
  api?: StandaloneReadApi;
  initialSuggestion?: StandaloneProjectSuggestion;
}) {
  const [suggestion, setSuggestion] = useState<StandaloneProjectSuggestion | null>(initialSuggestion ?? null);
  const [error, setError] = useState<string | null>(null);
  const [choiceError, setChoiceError] = useState<string | null>(null);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onCancel);

  useEffect(() => {
    if (initialSuggestion) return;
    let cancelled = false;
    api.projectSuggestion(path)
      .then((next) => { if (!cancelled) setSuggestion(next); })
      .catch((failure) => { if (!cancelled) setError(viewerErrorText(failure)); });
    return () => { cancelled = true; };
  }, [api, initialSuggestion, path]);

  async function chooseAnother() {
    setChoiceError(null);
    const chosen = await api.pickFolder("Choose the folder to add as a project");
    if (!chosen) return;
    if (!viewerFolderContains(chosen, path)) {
      setChoiceError(`${displayLocalPath(chosen)} doesn't contain ${viewerFileName(path)}. Choose a folder that contains it. Nothing was added.`);
      return;
    }
    onAdd(chosen);
  }

  const suggested = suggestion?.suggestedRoot ?? null;
  const broad = !suggested ? suggestion?.broadFolder ?? null : null;
  const known = suggestion?.knownProjectRoot ?? null;
  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={onCancel}>
      <div ref={dialogRef} className="command-dialog viewer-add-dialog" role="dialog" aria-modal="true" aria-labelledby="viewer-add-title" onMouseDown={(event) => event.stopPropagation()} onKeyDown={onDialogKeyDown}>
        <header className="dialog-header">
          <div>
            <strong id="viewer-add-title">Add a folder to your projects</strong>
            <span title={displayLocalPath(path)}>{displayLocalPath(path)}</span>
          </div>
          <button className="icon-button" type="button" onClick={onCancel} aria-label="Cancel adding a folder" data-help="Close without adding anything. Nothing is added or scanned."><X size={16} /></button>
        </header>
        <div className="viewer-add-body">
          {error ? <p role="status">{error}</p> : null}
          {!suggestion && !error ? <p className="muted">Looking for the nearest project folder…</p> : null}
          {known ? <p>This is already in your project folder {displayLocalPath(known)}. Open it from your projects to see it there.</p> : null}
          {!known && suggested ? <p>{viewerSuggestionBody(suggested)}</p> : null}
          {!known && broad ? <p>{viewerBroadFolderBody(path, broad)}</p> : null}
          {choiceError ? <p role="alert">{choiceError}</p> : null}
        </div>
        <footer className="viewer-add-actions">
          {!known && suggested ? (
            <button data-dialog-initial-focus type="button" className="primary-button" onClick={() => onAdd(suggested)} data-help="Add this folder to your projects and scan it. Scanning only reads your files.">
              <FolderPlus size={15} /> Add {viewerFileName(suggested)}
            </button>
          ) : null}
          {!known ? (
            <button type="button" onClick={() => void chooseAnother()} data-help="Pick a different folder that contains this file. Code Hangar checks it before adding and scanning it.">
              <FolderOpen size={15} /> Choose another folder…
            </button>
          ) : null}
          <button type="button" onClick={onCancel} data-help="Close without adding anything. Nothing is added or scanned.">Cancel</button>
        </footer>
      </div>
    </div>
  );
}
