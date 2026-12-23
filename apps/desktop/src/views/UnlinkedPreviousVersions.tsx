import { History, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { UnlinkedPreviousVersion } from "../types";
import { displayLocalPath, formatBytes, formatTimestamp } from "../ui";
import { snapshotOriginLabel } from "./project-center/PreviousVersions";

/**
 * Recovery: previous versions kept by Start over › Keep Recovery, or of a
 * project removed from the list, that no file in Code Hangar's list leads to.
 * A kept version links to its file again by
 * itself once that file is back at the same place; these couldn't, because the
 * file was moved, renamed or deleted, or its project isn't back yet. Nothing is
 * left on disk that no screen shows: each one
 * can be deleted here, one confirmation each. Delete removes only Code
 * Hangar's own saved copy, never a project file.
 */
export const UNLINKED_VERSIONS_TITLE = "Previous versions not linked to a file";
export const UNLINKED_VERSIONS_INTRO = "Code Hangar kept these when you started over or removed their project from the list, but no file in Code Hangar's list is at their place now. Each one links to its file again by itself once the file is back there. Delete removes only Code Hangar's saved copy, never a project file.";
/** Hover help on a Delete… button that is off while another delete waits for an answer. */
export const UNLINKED_VERSIONS_DELETE_OPEN_HELP = "Finish or cancel the delete that's already open first.";
export const UNLINKED_VERSIONS_CARD_HELP ="Previous versions Code Hangar kept when you started over or removed their project, whose file it can't find in its list. They still use space until you delete them.";

/** Why this version isn't linked, and whether it can still come back by itself. */
export function unlinkedVersionReasonText(reason: UnlinkedPreviousVersion["reason"]): string {
  return reason === "projectNotListed"
    ? "Its project isn't in your list. Add the project again and this version links to its file, if the file is still at this place."
    : "Its project is back, but no file is at this place any more. The file was moved, renamed or deleted, so this version can't link to it.";
}

/** What deleting one does, said in the confirmation before anything happens. */
export function unlinkedVersionConfirmText(reason: UnlinkedPreviousVersion["reason"]): string {
  const base = "Code Hangar deletes its saved copy of this version for good. Your project files aren't touched.";
  return reason === "projectNotListed"
    ? `${base} If you add the project back later, this version won't come back.`
    : base;
}

function fileName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

function savedAt(value: string): string {
  const timestamp = Date.parse(value);
  return Number.isNaN(timestamp) ? value : formatTimestamp(timestamp);
}

/** The list itself, without loading: rendered by the card below and by tests. */
export function UnlinkedPreviousVersionsPanel({
  versions,
  confirmId,
  busyId,
  message,
  deleteOffReason = null,
  advancedMode = false,
  onAskDelete,
  onCancelDelete,
  onDelete
}: {
  versions: UnlinkedPreviousVersion[];
  confirmId: number | null;
  busyId: number | null;
  message: string | null;
  /** Why Delete is off right now (for example, another file action is running). */
  deleteOffReason?: string | null;
  advancedMode?: boolean;
  onAskDelete: (id: number) => void;
  onCancelDelete: () => void;
  onDelete: (id: number) => void;
}) {
  const busy = busyId !== null;
  const total = versions.reduce((sum, version) => sum + version.bytes, 0);
  // Keyboard focus: opening a confirmation moves focus to "Keep it" (autoFocus);
  // "Keep it" puts focus back on the Delete… button that opened it; after a
  // delete, focus goes to the result message, because that row is gone.
  const triggers = useRef(new Map<number, HTMLButtonElement>());
  const messageRef = useRef<HTMLParagraphElement>(null);
  const lastConfirmId = useRef<number | null>(null);
  const keptId = useRef<number | null>(null);
  useEffect(() => {
    if (confirmId !== null) {
      lastConfirmId.current = confirmId;
      return;
    }
    const closed = lastConfirmId.current;
    lastConfirmId.current = null;
    if (closed === null) return;
    const trigger = keptId.current === closed ? triggers.current.get(closed) : undefined;
    keptId.current = null;
    if (trigger && trigger.isConnected && !trigger.disabled) trigger.focus();
    else messageRef.current?.focus();
  }, [confirmId]);
  const triggerRef = (id: number) => (node: HTMLButtonElement | null) => {
    if (node) triggers.current.set(id, node);
    else triggers.current.delete(id);
  };
  const keepIt = () => {
    keptId.current = confirmId;
    onCancelDelete();
  };
  return (
    <section className="activity-card unlinked-versions-card" aria-labelledby="unlinked-versions-heading" data-help={UNLINKED_VERSIONS_CARD_HELP}>
      <h3 id="unlinked-versions-heading"><History size={15} aria-hidden="true" /> {UNLINKED_VERSIONS_TITLE}</h3>
      <p className="muted help-copy">{UNLINKED_VERSIONS_INTRO}</p>
      <p className="muted help-copy">
        {versions.length === 1 ? "1 version" : `${versions.length} versions`} · about {formatBytes(total)} of saved copies
      </p>
      {message ? <p ref={messageRef} className="unlinked-versions-result" role="status" tabIndex={-1}>{message}</p> : null}
      <ul className="unlinked-versions-list">
        {versions.map((version) => {
          const shownPath = displayLocalPath(version.path);
          const name = fileName(version.path);
          const confirming = confirmId === version.id;
          return (
            <li className="activity-row unlinked-version-row" key={version.id}>
              <div>
                <strong title={shownPath}>{shownPath}</strong>
                <span>
                  {snapshotOriginLabel(version.origin)} · saved {savedAt(version.createdAt)}
                  {advancedMode ? ` · version #${version.id}` : ""}
                </span>
                <small>{unlinkedVersionReasonText(version.reason)}</small>
                {confirming ? (
                  <div className="unlinked-version-confirm" role="group" aria-label={`Delete the previous version of ${name}`}>
                    <p>{unlinkedVersionConfirmText(version.reason)}</p>
                    <div className="unlinked-version-actions">
                      <button type="button" className="secondary-button" autoFocus disabled={busy} onClick={keepIt} data-help="Keeps this previous version. Nothing is deleted.">
                        Keep it
                      </button>
                      <button
                        type="button"
                        className="danger-button"
                        disabled={busy || deleteOffReason !== null}
                        onClick={() => onDelete(version.id)}
                        data-help={deleteOffReason ?? "Deletes Code Hangar's saved copy of this version for good. Your project files aren't touched."}
                      >
                        <Trash2 size={14} aria-hidden="true" /> {busyId === version.id ? "Deleting…" : "Delete this version"}
                      </button>
                    </div>
                  </div>
                ) : null}
              </div>
              <div className="activity-actions">
                <small>{formatBytes(version.bytes)}</small>
                {confirming ? null : (
                  <button
                    ref={triggerRef(version.id)}
                    type="button"
                    className="secondary-button"
                    aria-label={`Delete the previous version of ${name}…`}
                    disabled={busy || confirmId !== null || deleteOffReason !== null}
                    onClick={() => onAskDelete(version.id)}
                    data-help={deleteOffReason ?? (confirmId !== null ? UNLINKED_VERSIONS_DELETE_OPEN_HELP : "Asks first, then deletes Code Hangar's saved copy of this version. Your project files aren't touched.")}
                  >
                    Delete…
                  </button>
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/**
 * Loads the unlinked previous versions and shows them. Renders nothing while
 * there are none. Loads again whenever `refreshKey` changes (Recovery was
 * refreshed) and reports how many there are, so Recovery doesn't call itself
 * empty while some wait here.
 */
export function UnlinkedPreviousVersions({
  refreshKey,
  deleteOffReason = null,
  advancedMode = false,
  onCountChange,
  setStatusText
}: {
  refreshKey?: unknown;
  deleteOffReason?: string | null;
  advancedMode?: boolean;
  onCountChange?: (inventory: { key: unknown; count: number | null }) => void;
  setStatusText?: (value: string) => void;
}) {
  const [versions, setVersions] = useState<UnlinkedPreviousVersion[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [confirmId, setConfirmId] = useState<number | null>(null);
  const [busyId, setBusyId] = useState<number | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const mounted = useRef(true);
  const readSequence = useRef(0);
  // The last version was just deleted, so the list (and the focused control in
  // it) is gone: put keyboard focus on the result message instead of nowhere.
  const focusLostResult = useCallback((node: HTMLParagraphElement | null) => {
    if (node && (document.activeElement === null || document.activeElement === document.body)) node.focus();
  }, []);

  const load = useCallback(async () => {
    const request = ++readSequence.current;
    onCountChange?.({ key: refreshKey, count: null });
    try {
      const next = await api.unlinkedPreviousVersions();
      if (!mounted.current || request !== readSequence.current) return;
      setVersions(next);
      setLoadError(null);
      onCountChange?.({ key: refreshKey, count: next.length });
    } catch (error) {
      if (!mounted.current || request !== readSequence.current) return;
      const reason = (error instanceof Error ? error.message : String(error)).replace(/[.\s]+$/, "");
      setLoadError(`Couldn't list previous versions that aren't linked to a file (${reason}).`);
    }
  }, [onCountChange, refreshKey]);

  useEffect(() => {
    mounted.current = true;
    void load();
    return () => {
      mounted.current = false;
      readSequence.current += 1;
    };
  }, [load]);

  // A delete can finish after Refresh started reading a newer inventory.
  const latestLoad = useRef(load);
  useEffect(() => { latestLoad.current = load; }, [load]);

  const remove = async (id: number) => {
    if (confirmId !== id || busyId !== null) return;
    setBusyId(id);
    setMessage(null);
    try {
      const result = await api.deleteUnlinkedPreviousVersion(id);
      if (!mounted.current) return;
      setMessage(result.message);
      setStatusText?.(result.message);
      setConfirmId(null);
    } catch (error) {
      if (!mounted.current) return;
      const reason = error instanceof Error ? error.message : String(error);
      const text = reason.startsWith("Didn't") ? reason : `Couldn't delete this previous version: ${reason}`;
      setMessage(text);
      setStatusText?.(text);
    } finally {
      if (mounted.current) {
        setBusyId(null);
        await latestLoad.current();
      }
    }
  };

  if (loadError) return (
    <div className="unlinked-versions-result">
      <p role="status">{loadError}</p>
      <button type="button" className="secondary-button" data-help="Read the list of saved versions again. Nothing changes." onClick={() => void load()}>Retry previous versions</button>
    </div>
  );
  if (versions.length === 0) {
    return message ? <p ref={focusLostResult} className="unlinked-versions-result" role="status" tabIndex={-1}>{message}</p> : null;
  }
  return (
    <UnlinkedPreviousVersionsPanel
      versions={versions}
      confirmId={confirmId}
      busyId={busyId}
      message={message}
      deleteOffReason={deleteOffReason}
      advancedMode={advancedMode}
      onAskDelete={(id) => {
        setConfirmId(id);
        setMessage(null);
      }}
      onCancelDelete={() => setConfirmId(null)}
      onDelete={(id) => void remove(id)}
    />
  );
}
