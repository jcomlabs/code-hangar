import { AlertTriangle } from "lucide-react";
import type { RecoveryPending } from "../types";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import { isReviewDeleteKind } from "../useReviewDelete";

// The startup question after an action that didn't finish. Part of the main
// bundle: a chunk that failed to load would leave the app blank at start.

// Journal kinds and statuses stay backend identifiers; the dialog reads them
// as plain actions and shows the raw values only in Detailed view.
function unfinishedActionLabel(kind: string) {
  switch (kind) {
    case "quarantine":
      return "Move to a recovery folder";
    case "restore":
      return "Restore";
    case "permanent_delete":
    case "permanent_delete_batch":
      return "Delete permanently";
    case "delete_after_backup":
      return "Back up, then delete";
    case "delete_no_backup":
      return "Delete permanently, no backup";
    case "recycle":
      return "Send to the Recycle Bin";
    case "backup":
      return "Back up";
    case "object_archive":
      return "Safety archive";
    default:
      return "File action";
  }
}

function unfinishedActionStatus(status: string) {
  switch (status) {
    case "waiting_for_uac":
      return "Stopped while waiting for Windows permission";
    case "verifying":
      return "Stopped while checking the files";
    case "planned":
    case "pending":
      return "Stopped before it started";
    case "executing":
      return "Stopped partway";
    default:
      return "Didn't finish";
  }
}

export function RecoveryRequiredDialog({
  state,
  showTechnical,
  resolving,
  onRollback,
  onFreeze
}: {
  state: RecoveryPending;
  showTechnical: boolean;
  resolving: "rollback" | null;
  onRollback: () => void;
  onFreeze: () => void;
}) {
  const totals = state.operations.reduce(
    (acc, operation) => ({
      done: acc.done + operation.doneItems,
      pending: acc.pending + operation.pendingItems,
      failed: acc.failed + operation.failedItems,
      total: acc.total + operation.totalItems
    }),
    { done: 0, pending: 0, failed: 0, total: 0 }
  );
  const several = state.operations.length > 1;
  // Escape must not decide for the person here: both choices are buttons, and the safe one has the focus.
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(() => undefined);
  return (
    <div className="dialog-backdrop recovery-backdrop" role="presentation">
      <div className="recovery-dialog" ref={dialogRef} onKeyDown={onDialogKeyDown} role="dialog" aria-modal="true" aria-labelledby="recovery-required-title">
        <div className="recovery-dialog-heading">
          <AlertTriangle size={20} />
          <div>
            <h2 id="recovery-required-title">{several ? "Earlier actions didn't finish" : "An earlier action didn't finish"}</h2>
            <p>Code Hangar was stopped in the middle of a backup, move, restore or permanent delete. Choose what to do before it changes any more files.</p>
            {state.operations.some((operation) => isReviewDeleteKind(operation.kind)) ? (
              <p>A delete from Review &amp; clean is only checked, never undone: Code Hangar won't delete any more or bring deleted files back.</p>
            ) : null}
          </div>
        </div>
        <div className="recovery-summary-grid">
          <div>
            <span>Unfinished actions</span>
            <strong>{state.operations.length}</strong>
          </div>
          <div>
            <span>Files in total</span>
            <strong>{totals.total}</strong>
          </div>
          <div>
            <span>Done</span>
            <strong>{totals.done}</strong>
          </div>
          <div>
            <span>Not done yet</span>
            <strong>{totals.pending}</strong>
          </div>
          <div>
            <span>Failed</span>
            <strong>{totals.failed}</strong>
          </div>
        </div>
        <div className="recovery-operation-list">
          {state.operations.map((operation) => (
            <div className="recovery-operation-row" key={operation.id}>
              <div>
                <strong>{unfinishedActionLabel(operation.kind)}</strong>
                <span>{unfinishedActionStatus(operation.status)}</span>
              </div>
              <small>
                {operation.doneItems} of {operation.totalItems} {operation.totalItems === 1 ? "file" : "files"} done{operation.failedItems > 0 ? ` · ${operation.failedItems} failed` : ""}
                {showTechnical ? ` · Reference for support: #${operation.id} · ${operation.kind} · ${operation.status}${operation.targetNodeId != null ? ` · item ${operation.targetNodeId}` : ""}` : ""}
              </small>
            </div>
          ))}
        </div>
        <div className="recovery-choice-grid">
          <button type="button" className="action-button" disabled={Boolean(resolving)} onClick={onRollback} data-help="Puts moved files back where it can. It never overwrites a file that's already there, and never continues the old action.">
            {resolving === "rollback" ? "Undoing…" : several ? "Undo the unfinished actions" : "Undo the unfinished action"}
          </button>
          <button type="button" className="secondary-button" data-dialog-initial-focus disabled={Boolean(resolving)} onClick={onFreeze} data-help="Nothing changes now. You can keep browsing, but back up, move, restore and delete stay off until the unfinished action is undone. Code Hangar asks again next time it starts.">
            Decide later
          </button>
        </div>
        <p className="recovery-footnote">
          Code Hangar never continues an unfinished action by itself. Decide later is a pause, not a fix: browsing still works, but back up, move, restore and delete stay off until the unfinished action is undone.
        </p>
      </div>
    </div>
  );
}
