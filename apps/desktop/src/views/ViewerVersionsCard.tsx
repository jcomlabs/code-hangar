import { AlertTriangle, Trash2 } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";

import { viewerErrorText, type StandaloneApi } from "../standalone/standaloneApi";
import { viewerApi as defaultApi } from "../standalone/standaloneEditApi";
import { viewerFileName } from "../standalone/standaloneRouting";
import type { StandaloneVersionsSummary, StandaloneViewerSettings } from "../standalone/standaloneTypes";
import { displayLocalPath, formatBytes } from "../ui";
import { focusIfFocusLost, useInlineConfirmFocus } from "../useInlineConfirmFocus";
import "./standalone.css";

export const VIEWER_VERSIONS_CARD_TITLE = "Previous versions of files outside your projects";

export function viewerVersionsCardLine(summary: Pick<StandaloneVersionsSummary, "files" | "versions" | "bytes">): string {
  const files = `${summary.files.toLocaleString()} ${summary.files === 1 ? "file" : "files"}`;
  const versions = `${summary.versions.toLocaleString()} ${summary.versions === 1 ? "version" : "versions"}`;
  return `${files} · ${versions} · ${formatBytes(summary.bytes)}. Kept in Code Hangar's data folder by an older version of Code Hangar, so you can undo edits made in Viewer. Saves now keep the text from before as an old copy instead (like notas.old.md).`;
}

/** The Settings switch for where Viewer saves keep their old copies. */
export const VIEWER_OLD_COPY_SETTING = {
  label: "Keep the old copy next to the file",
  off: "When you save a file in Viewer, Code Hangar keeps the text from before as an old copy (like notas.old.md) in its own folder, not in yours.",
  on: "When you save a file in Viewer, Code Hangar keeps the text from before as an old copy (like notas.old.md) next to the file.",
  warning: "AI tools may read an old copy next to a file as if it were the current text.",
  aiFolders: "Files in folders AI tools load by themselves (.claude/commands, .cursor/rules and similar) always keep their old copies in Code Hangar's folder, even when this is on, because a copy there would become a live command or rule.",
  existing: "Old copies already kept stay where they are, and Viewer still lists them."
} as const;

/** What the switch says about itself, for its help and the line below it. */
export function viewerOldCopySettingHelp(on: boolean): string {
  const copy = VIEWER_OLD_COPY_SETTING;
  return `${on ? copy.on : copy.off} ${copy.warning} ${copy.aiFolders} ${copy.existing}`;
}

export function viewerVersionsDeleteAllQuestion(versions: number): string {
  return `Delete all ${versions.toLocaleString()} previous versions of files you edited in Viewer? This can't be undone. The files themselves stay as they are.`;
}

export function viewerInterruptedLine(path: string): string {
  return `A save didn't finish: ${viewerFileName(path)}. Open it in Viewer to check it.`;
}

/**
 * Settings › Project folders: where Viewer saves keep their old copies (a
 * switch), and what Viewer keeps on disk, so nothing stays there that no
 * screen shows. Hidden in an edition that only reads, when there is also
 * nothing kept.
 */
export function ViewerVersionsCard({
  api = defaultApi,
  initialSummary,
  initialSettings,
  initialConfirming = false,
  onOpenInViewer
}: {
  api?: StandaloneApi;
  initialSummary?: StandaloneVersionsSummary | null;
  /** For tests and first paint: the Viewer's settings, already read (null: an edition that only reads). */
  initialSettings?: StandaloneViewerSettings | null;
  /** For tests and first paint: render with the delete confirmation open. */
  initialConfirming?: boolean;
  onOpenInViewer?: (path: string) => void;
}) {
  const [summary, setSummary] = useState<StandaloneVersionsSummary | null>(initialSummary ?? null);
  const [settings, setSettings] = useState<StandaloneViewerSettings | null>(initialSettings ?? null);
  const [confirming, setConfirming] = useState(initialConfirming);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  // Keyboard focus (UI-7): Cancel or Escape goes back to Delete all; after a
  // delete, focus goes to the result message. These hooks sit above the early return.
  const statusRef = useRef<HTMLParagraphElement>(null);
  // The lone result left when a delete empties the card takes lost focus; a
  // message from a failed first count never does.
  const deletedRef = useRef(false);
  const focusLoneResult = useCallback((node: HTMLParagraphElement | null) => {
    if (!node || !deletedRef.current) return;
    deletedRef.current = false;
    focusIfFocusLost(node);
  }, []);
  const questionId = useId();
  const { triggerRef, markCancelled, onConfirmKeyDown } = useInlineConfirmFocus(confirming ? "delete" : null, () => [statusRef.current]);
  const cancelDelete = () => {
    markCancelled();
    setConfirming(false);
  };

  const load = useCallback(() => {
    api.versionsSummary()
      .then((next) => setSummary(next))
      .catch((failure) => setStatus(viewerErrorText(failure)));
  }, [api]);

  useEffect(() => {
    if (initialSummary !== undefined) return;
    load();
  }, [initialSummary, load]);

  useEffect(() => {
    if (initialSettings !== undefined) return;
    api.viewerSettings()
      .then((next) => setSettings(next))
      .catch(() => setSettings(null));
  }, [api, initialSettings]);

  async function setKeepNextToFile(on: boolean) {
    setBusy(true);
    try {
      setSettings(await api.setKeepOldCopyNextToFile(on));
      setStatus(on
        ? "From now on, saves in Viewer keep the old copy next to the file, except in folders AI tools load by themselves."
        : "From now on, saves in Viewer keep the old copy in Code Hangar's own folder.");
    } catch (failure) {
      setStatus(viewerErrorText(failure));
    } finally {
      setBusy(false);
    }
  }

  async function deleteAll() {
    setBusy(true);
    try {
      const removed = await api.versionsEraseAll();
      deletedRef.current = true;
      setStatus(`Deleted ${removed.toLocaleString()} previous ${removed === 1 ? "version" : "versions"}. The files themselves weren't changed.`);
      setConfirming(false);
      load();
    } catch (failure) {
      setStatus(viewerErrorText(failure));
    } finally {
      setBusy(false);
    }
  }

  const interrupted = summary?.interrupted ?? [];
  const nothingKept = !summary || (summary.files === 0 && summary.versions === 0 && interrupted.length === 0);
  if (nothingKept && !settings) {
    return status ? <p ref={focusLoneResult} className="muted" role="status" tabIndex={-1}>{status}</p> : null;
  }
  const keepNextToFile = Boolean(settings?.keepOldCopyNextToFile);
  return (
    <div className="dashboard-card viewer-versions-card" data-help="Where saves made in Viewer keep the text from before, and copies an older version of Code Hangar kept in its data folder so you can undo. They're never part of your projects. Old copies (like notas.old.md) aren't counted here and are never deleted from here.">
      <h3>{VIEWER_VERSIONS_CARD_TITLE}</h3>
      {settings ? (
        <div className="viewer-old-copy-setting">
          <label className="toggle-row" data-help={viewerOldCopySettingHelp(keepNextToFile)}>
            <input type="checkbox" checked={keepNextToFile} disabled={busy} onChange={(event) => void setKeepNextToFile(event.target.checked)} />
            <span>{VIEWER_OLD_COPY_SETTING.label}</span>
          </label>
          <p className="muted help-copy">{keepNextToFile ? VIEWER_OLD_COPY_SETTING.on : VIEWER_OLD_COPY_SETTING.off} {VIEWER_OLD_COPY_SETTING.warning}</p>
          <p className="muted help-copy">{VIEWER_OLD_COPY_SETTING.aiFolders}</p>
        </div>
      ) : null}
      {summary && summary.versions > 0 ? <p className="muted help-copy">{viewerVersionsCardLine(summary)}</p> : null}
      {interrupted.length > 0 ? (
        <ul className="viewer-versions-interrupted">
          {interrupted.map((entry) => (
            <li key={entry.path}>
              <AlertTriangle size={14} />
              <span title={displayLocalPath(entry.path)}>{viewerInterruptedLine(entry.path)}</span>
              {onOpenInViewer ? <button type="button" className="inline-link" onClick={() => onOpenInViewer(entry.path)} data-help="Open this file in Viewer to put back the text from before, or keep it as it is.">Open in Viewer</button> : null}
            </li>
          ))}
        </ul>
      ) : null}
      {!summary || summary.versions === 0 ? null : confirming ? (
        <div className="viewer-versions-confirm" role="group" aria-label="Delete all previous versions" aria-describedby={questionId} onKeyDown={onConfirmKeyDown(cancelDelete, busy)}>
          <p id={questionId}>{viewerVersionsDeleteAllQuestion(summary.versions)}</p>
          <button type="button" className="danger-button" disabled={busy} onClick={() => void deleteAll()} data-help="Delete every previous version kept in Code Hangar's data folder for files you edited in Viewer. The files and their old copies stay as they are.">Delete all</button>
          <button type="button" autoFocus disabled={busy} onClick={cancelDelete} data-help="Keep the previous versions.">Cancel</button>
        </div>
      ) : (
        <button type="button" ref={triggerRef("delete")} className="danger-button" disabled={busy || summary.versions === 0} onClick={() => setConfirming(true)} data-help="Asks first. Deletes every previous version kept in Code Hangar's data folder for files you edited in Viewer; the files and their old copies stay as they are.">
          <Trash2 size={14} /> Delete all
        </button>
      )}
      {status ? <p ref={statusRef} className="muted" role="status" tabIndex={-1}>{status}</p> : null}
    </div>
  );
}
