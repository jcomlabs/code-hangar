import { LockKeyhole, ShieldCheck, X } from "lucide-react";
import { memo, useEffect, useState } from "react";
import { useDialogFocusTrap } from "../../useDialogFocusTrap";

export const ChangeAccessDialog = memo(function ChangeAccessDialog({
  projectName,
  nextStep = null,
  onCancel,
  onUnlock
}: {
  projectName: string;
  /** One sentence naming what opens right after editing is turned on. */
  nextStep?: string | null;
  onCancel: () => void;
  onUnlock: () => void | Promise<void>;
}) {
  const [acknowledged, setAcknowledged] = useState(false);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onCancel);

  useEffect(() => {
    setAcknowledged(false);
  }, [projectName]);

  return (
    <div ref={dialogRef} className="modal-overlay change-access-overlay" role="dialog" aria-modal="true" aria-label="Turn on editing" onKeyDown={onDialogKeyDown}>
      <div className="modal change-access-dialog">
        <header className="change-review-heading">
          <div>
            <span>Editing is off</span>
            <strong><LockKeyhole size={18} /> Turn on editing for this project</strong>
            <small>{projectName}</small>
          </div>
          <button className="icon-button" type="button" aria-label="Keep editing off" data-help="Close this without turning on editing. Nothing changes." onClick={onCancel}><X size={16} /></button>
        </header>

        <div className="change-access-warning">
          <ShieldCheck size={20} />
          <div>
            <strong>You only need this to change a file.</strong>
            <p>Reading, searching and checking never need it. Turning editing on writes nothing by itself.</p>
          </div>
        </div>

        <ul className="change-access-rules">
          <li>Windows asks you once now. Your saves in this project then don't ask again until editing is off.</li>
          <li>Before each save, you see exactly which lines change.</li>
          <li>A previous version is saved first, so you can undo.</li>
          <li>Code Hangar never commits, pushes or changes a Git branch.</li>
          <li>Editing turns off again when you change project or close Code Hangar.</li>
        </ul>

        <label className="change-access-check">
          <input type="checkbox" checked={acknowledged} onChange={(event) => setAcknowledged(event.target.checked)} />
          <span>I understand that saving a change edits the real file on this PC.</span>
        </label>

        <footer className="change-review-actions">
          <span>{nextStep ? `${nextStep} ` : ""}Nothing changes until you review and save a change.</span>
          <div>
            <button data-dialog-initial-focus type="button" data-help="Close this without turning on editing. Nothing changes." onClick={onCancel}>Keep editing off</button>
            <button type="button" className="primary-button" data-help="Turn on editing for this project until you change project or close Code Hangar. Windows asks once. This writes nothing by itself." onClick={onUnlock} disabled={!acknowledged}>
              <LockKeyhole size={15} /> Turn on editing
            </button>
          </div>
        </footer>
      </div>
    </div>
  );
});
