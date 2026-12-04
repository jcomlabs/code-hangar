import { FolderPlus } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { KeptNote } from "../types";

/**
 * Settings › Project folders: notes kept when their project was removed from
 * Code Hangar's list, still waiting to come back. A kept note comes back by
 * itself when exactly the same folder is added again and its file is listed.
 * Code Hangar never deletes one by itself; the
 * person can delete one note, or every waiting note of one folder, here.
 * Note text is shown as plain text: React escapes it, nothing is rendered as
 * Markdown or HTML.
 */
export const KEPT_NOTES_TITLE = "Kept notes from removed projects";
export const KEPT_NOTES_INTRO = "You kept these notes when you removed their projects. Each one comes back when you add the same folder again and its file is there. Code Hangar never deletes them by itself.";
export const KEPT_NOTES_CARD_HELP = "Notes and comments you kept from removed projects. They stay on this PC until they come back or you delete them.";
export const KEPT_NOTES_ADD_HELP = "Opens Add projects. Add this same folder again and these notes come back after its scan.";

export interface KeptNoteFolder {
  folderKey: string;
  folder: string;
  reason: KeptNote["reason"];
  notes: KeptNote[];
}

/** One group per folder, in the order the backend listed them (newest kept first). */
export function groupKeptNotes(notes: KeptNote[]): KeptNoteFolder[] {
  const groups = new Map<string, KeptNoteFolder>();
  for (const note of notes) {
    const group = groups.get(note.folderKey);
    if (group) {
      group.notes.push(note);
      // Any note still waiting for the folder itself means the folder isn't in the list.
      if (note.reason === "folderNotAdded") group.reason = "folderNotAdded";
    } else {
      groups.set(note.folderKey, { folderKey: note.folderKey, folder: note.folder, reason: note.reason, notes: [note] });
    }
  }
  return [...groups.values()];
}

export function keptNotesCountLabel(count: number): string {
  return `${count} note${count === 1 ? "" : "s"}`;
}

/** What the note was on, in plain words. */
export function keptNoteItemLabel(note: Pick<KeptNote, "kind" | "itemPath" | "lineStart" | "lineEnd">): string {
  const place = note.itemPath === "" ? "the project" : note.itemPath;
  if (note.kind === "codeNote") {
    const lines = note.lineStart == null
      ? ""
      : note.lineEnd == null || note.lineEnd === note.lineStart
        ? `, line ${note.lineStart}`
        : `, lines ${note.lineStart}–${note.lineEnd}`;
    return `Note on ${place}${lines}`;
  }
  return `Comment on ${place}`;
}

/** Why this folder's notes haven't come back, and what brings them back. */
export function keptNotesReasonText(reason: KeptNote["reason"]): string {
  return reason === "folderNotAdded"
    ? "This folder isn't in your list. Add it again and these notes come back."
    : "This folder is back in your list, but these files aren't. A note comes back if its file appears after a re-scan.";
}

export function keptNoteDate(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

export function keptNotesDeletedMessage(requested: number, deleted: number): string {
  if (deleted === 0) {
    return requested === 1
      ? "That note had already come back or been deleted. Nothing else changed."
      : "Those notes had already come back or been deleted. Nothing else changed.";
  }
  const done = deleted === 1 ? "1 kept note deleted." : `${deleted} kept notes deleted.`;
  return `${done} Your files and your other notes didn't change.`;
}

export type KeptNotesConfirm =
  | { scope: "note"; kind: KeptNote["kind"]; id: number }
  | { scope: "folder"; folderKey: string }
  | null;

function sameNote(confirm: KeptNotesConfirm, note: KeptNote) {
  return confirm?.scope === "note" && confirm.kind === note.kind && confirm.id === note.id;
}

/** One key per Delete… button, so focus can go back to the button that opened a confirmation. */
function confirmKey(confirm: KeptNotesConfirm): string | null {
  if (confirm === null) return null;
  return confirm.scope === "note" ? `note-${confirm.kind}-${confirm.id}` : `folder-${confirm.folderKey}`;
}

/** Hover help on a Delete… button that is off while another delete waits for an answer. */
export const KEPT_NOTES_DELETE_OPEN_HELP = "Finish or cancel the delete that's already open first.";

/** The list itself, without loading: rendered by KeptNotesCard and by tests. */
export function KeptNotesPanel({
  notes,
  confirm,
  acknowledged,
  busy,
  message,
  onAddProjects,
  onAskDelete,
  onCancelDelete,
  onAcknowledge,
  onDelete
}: {
  notes: KeptNote[];
  confirm: KeptNotesConfirm;
  acknowledged: boolean;
  busy: boolean;
  message: string | null;
  onAddProjects?: () => void;
  onAskDelete: (confirm: Exclude<KeptNotesConfirm, null>) => void;
  onCancelDelete: () => void;
  onAcknowledge: (value: boolean) => void;
  onDelete: () => void;
}) {
  const groups = groupKeptNotes(notes);
  // Keyboard focus: opening a confirmation moves focus into it (autoFocus on
  // its checkbox); Cancel puts focus back on the Delete… button that opened it;
  // after a delete, focus goes to the result message, because that row is gone.
  const openKey = confirmKey(confirm);
  const triggers = useRef(new Map<string, HTMLButtonElement>());
  const messageRef = useRef<HTMLParagraphElement>(null);
  const lastOpenKey = useRef<string | null>(null);
  const cancelledKey = useRef<string | null>(null);
  useEffect(() => {
    if (openKey !== null) {
      lastOpenKey.current = openKey;
      return;
    }
    const closed = lastOpenKey.current;
    lastOpenKey.current = null;
    if (closed === null) return;
    const trigger = cancelledKey.current === closed ? triggers.current.get(closed) : undefined;
    cancelledKey.current = null;
    if (trigger && trigger.isConnected && !trigger.disabled) trigger.focus();
    else messageRef.current?.focus();
  }, [openKey]);
  const triggerRef = (key: string) => (node: HTMLButtonElement | null) => {
    if (node) triggers.current.set(key, node);
    else triggers.current.delete(key);
  };
  const cancelDelete = () => {
    cancelledKey.current = openKey;
    onCancelDelete();
  };
  const confirmRow = (count: number) => {
    const what = count === 1 ? "this note" : `these ${count} notes`;
    return (
      <div className="kept-note-confirm" role="group" aria-label={`Delete ${what}`}>
        <p>Erased for good. Code Hangar can't bring {count === 1 ? "it" : "them"} back. Your files don't change.</p>
        <label className="toggle-row">
          <input type="checkbox" autoFocus checked={acknowledged} disabled={busy} onChange={(event) => onAcknowledge(event.target.checked)} />
          <span>Delete {what} for good</span>
        </label>
        <div className="kept-note-actions">
          <button type="button" className="secondary-button" disabled={busy} onClick={cancelDelete} data-help={count === 1 ? "Keeps this note. Nothing is deleted." : "Keeps these notes. Nothing is deleted."}>
            Cancel
          </button>
          <button
            type="button"
            className="danger-button"
            disabled={busy || !acknowledged}
            onClick={onDelete}
            data-help={acknowledged ? `Deletes ${what} for good. Your files and your other notes don't change.` : "Tick the box above first. Nothing is deleted until you do."}
          >
            {busy ? "Deleting…" : count === 1 ? "Delete note" : `Delete ${count} notes`}
          </button>
        </div>
      </div>
    );
  };
  return (
    <div className="dashboard-card settings-kept-notes-card" data-help={KEPT_NOTES_CARD_HELP}>
      <h3>{KEPT_NOTES_TITLE}</h3>
      <p className="muted help-copy">{KEPT_NOTES_INTRO}</p>
      {message ? <p ref={messageRef} className="kept-notes-result" role="status" tabIndex={-1}>{message}</p> : null}
      {groups.map((group) => {
        const folderConfirm = confirm?.scope === "folder" && confirm.folderKey === group.folderKey;
        return (
          <section className="kept-notes-folder" key={group.folderKey} aria-label={`Kept notes from ${group.folder}`}>
            <div className="kept-notes-folder-head">
              <div className="kept-notes-folder-copy">
                <strong className="kept-notes-folder-path" title={group.folder}>{group.folder}</strong>
                <small>{keptNotesCountLabel(group.notes.length)} · {keptNotesReasonText(group.reason)}</small>
              </div>
              <div className="kept-note-actions">
                {group.reason === "folderNotAdded" && onAddProjects ? (
                  <button type="button" className="secondary-button" disabled={busy} onClick={onAddProjects} data-help={KEPT_NOTES_ADD_HELP}>
                    <FolderPlus size={14} /> Add projects…
                  </button>
                ) : null}
                {group.notes.length > 1 && !folderConfirm ? (
                  <button
                    ref={triggerRef(`folder-${group.folderKey}`)}
                    type="button"
                    className="secondary-button"
                    disabled={busy || confirm !== null}
                    aria-label={`Delete all ${group.notes.length} notes… from ${group.folder}`}
                    onClick={() => onAskDelete({ scope: "folder", folderKey: group.folderKey })}
                    data-help={confirm !== null ? KEPT_NOTES_DELETE_OPEN_HELP : `Asks first, then deletes the ${group.notes.length} kept notes from ${group.folder}. Your files don't change.`}
                  >
                    Delete all {group.notes.length} notes…
                  </button>
                ) : null}
              </div>
            </div>
            {folderConfirm ? confirmRow(group.notes.length) : null}
            <ul className="kept-notes-list">
              {group.notes.map((note) => (
                <li className="kept-note" key={`${note.kind}-${note.id}`}>
                  <div className="kept-note-head">
                    <span className="kept-note-place">{keptNoteItemLabel(note)}</span>
                    <small>Kept {keptNoteDate(note.keptAt)}</small>
                  </div>
                  <p className="kept-note-text">{note.preview}{note.truncated ? "…" : ""}</p>
                  {sameNote(confirm, note) ? confirmRow(1) : (
                    <div className="kept-note-actions">
                      <button
                        ref={triggerRef(`note-${note.kind}-${note.id}`)}
                        type="button"
                        className="secondary-button"
                        disabled={busy || confirm !== null}
                        aria-label={`Delete… ${keptNoteItemLabel(note)}`}
                        onClick={() => onAskDelete({ scope: "note", kind: note.kind, id: note.id })}
                        data-help={confirm !== null ? KEPT_NOTES_DELETE_OPEN_HELP : "Asks first, then deletes this kept note for good. Your files don't change."}
                      >
                        Delete…
                      </button>
                    </div>
                  )}
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </div>
  );
}

/**
 * Loads the waiting kept notes and shows them. Renders nothing while there
 * are none, so Settings stays short. Loads again whenever `refreshKey`
 * changes (a folder was added, removed or scanned).
 */
export function KeptNotesCard({ refreshKey, onAddProjects }: { refreshKey?: string; onAddProjects?: () => void }) {
  const [notes, setNotes] = useState<KeptNote[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<KeptNotesConfirm>(null);
  const [acknowledged, setAcknowledged] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const mounted = useRef(true);
  // The last note was just deleted, so the list (and the focused control in
  // it) is gone: put keyboard focus on the result message instead of nowhere.
  const focusLostResult = useCallback((node: HTMLParagraphElement | null) => {
    if (node && (document.activeElement === null || document.activeElement === document.body)) node.focus();
  }, []);

  const load = useCallback(async () => {
    try {
      const next = await api.keptNotesWaiting();
      if (!mounted.current) return;
      setNotes(next);
      setLoadError(null);
    } catch (error) {
      if (!mounted.current) return;
      const reason = (error instanceof Error ? error.message : String(error)).replace(/[.\s]+$/, "");
      setLoadError(`Couldn't list kept notes (${reason}). They're still kept. Open this page again to retry.`);
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    void load();
    return () => {
      mounted.current = false;
    };
  }, [load, refreshKey]);

  const cancel = () => {
    setConfirm(null);
    setAcknowledged(false);
  };

  const remove = async () => {
    if (!confirm || !acknowledged) return;
    const requested = confirm.scope === "note" ? 1 : notes.filter((note) => note.folderKey === confirm.folderKey).length;
    setBusy(true);
    setMessage(null);
    try {
      const deleted = confirm.scope === "note"
        ? await api.keptNoteDelete(confirm.kind, confirm.id)
        : await api.keptNotesDeleteFolder(confirm.folderKey);
      if (!mounted.current) return;
      setMessage(keptNotesDeletedMessage(requested, deleted));
      cancel();
    } catch (error) {
      if (!mounted.current) return;
      const reason = (error instanceof Error ? error.message : String(error)).replace(/[.\s]+$/, "");
      setMessage(`Couldn't delete: ${reason}. Nothing was deleted.`);
    } finally {
      if (mounted.current) setBusy(false);
      await load();
    }
  };

  if (loadError) return <p className="muted kept-notes-result" role="status">{loadError}</p>;
  if (notes.length === 0) {
    return message ? <p ref={focusLostResult} className="kept-notes-result" role="status" tabIndex={-1}>{message}</p> : null;
  }
  return (
    <KeptNotesPanel
      notes={notes}
      confirm={confirm}
      acknowledged={acknowledged}
      busy={busy}
      message={message}
      onAddProjects={onAddProjects}
      onAskDelete={(next) => {
        setConfirm(next);
        setAcknowledged(false);
        setMessage(null);
      }}
      onCancelDelete={cancel}
      onAcknowledge={setAcknowledged}
      onDelete={() => void remove()}
    />
  );
}
