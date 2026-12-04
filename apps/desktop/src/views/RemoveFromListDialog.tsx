import { Info } from "lucide-react";
import { useState } from "react";
import type { ProjectRemovalSummary } from "../types";
import { effectiveListRemovalChoice, listRemovalAcknowledgement } from "../removalChoiceWords";
import type { ListRemovalChoice } from "../removeProjectDialog";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import { RemovedNotesChoice, useRemovalNotesState } from "./RemovedNotesChoice";

/**
 * Remove from Code Hangar (list only). The folder and its files stay on the
 * PC. The person chooses what happens to the project's notes and comments;
 * when something would be erased for good, they tick a checkbox that names it.
 */
export function RemoveFromListDialog({
  message,
  loadSummary,
  onCancel,
  onConfirm
}: {
  /** "Remove X from Code Hangar?", a blank line, then what stays and what's forgotten. */
  message: string;
  /** Counts its notes and comments; null when there is no project entry to count. */
  loadSummary: (() => Promise<ProjectRemovalSummary>) | null;
  onCancel: () => void;
  onConfirm: (choice: ListRemovalChoice) => void;
}) {
  // Counted once per dialog: a new function from the parent must not restart it.
  const [load] = useState(() => loadSummary);
  const notesState = useRemovalNotesState(load);
  const [keepNotes, setKeepNotes] = useState(true);
  const [acknowledged, setAcknowledged] = useState(false);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onCancel);
  const acknowledgement = listRemovalAcknowledgement(notesState, keepNotes);
  const counting = notesState.status === "loading";
  const blocked = counting || (acknowledgement !== null && !acknowledged);
  const confirmHelp = counting
    ? "Code Hangar is counting your notes and comments first. It takes a moment."
    : acknowledgement !== null && !acknowledged
      ? "Tick the box above first. It names what would be erased for good."
      : "Removes it from Code Hangar's list. Its folder and files stay where they are.";

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={onCancel}>
      <div
        ref={dialogRef}
        className="command-dialog small confirm-action-dialog remove-from-list-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Remove from Code Hangar"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onDialogKeyDown}
      >
        <div className="confirm-action-message primary">
          <Info size={19} />
          <p>{message}</p>
        </div>
        <RemovedNotesChoice
          state={notesState}
          keepNotes={keepNotes}
          onChange={(value) => { setKeepNotes(value); setAcknowledged(false); }}
        />
        {acknowledgement ? (
          <label className="confirm-action-acknowledge" data-help="Confirms you know what is erased for good. Your folder and files are never touched.">
            <input type="checkbox" checked={acknowledged} onChange={(event) => setAcknowledged(event.target.checked)} />
            <span>{acknowledgement}</span>
          </label>
        ) : null}
        <div className="confirm-action-actions">
          <button
            data-dialog-initial-focus
            type="button"
            className="secondary-button"
            onClick={onCancel}
            data-help="Close without removing anything. Nothing changes."
          >
            Cancel
          </button>
          <button
            type="button"
            className="primary-button"
            disabled={blocked}
            onClick={() => onConfirm(effectiveListRemovalChoice(notesState, keepNotes))}
            data-help={confirmHelp}
          >
            Remove from Code Hangar
          </button>
        </div>
      </div>
    </div>
  );
}
