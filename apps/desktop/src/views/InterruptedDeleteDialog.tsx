import { AlertTriangle } from "lucide-react";

import { interruptedDeleteNotice } from "../interruptedDeleteWords";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import type { RecoveryOperation, RecoveryResolveDecision, ReviewDeleteOperationKind } from "../types";

/** A Recycle Bin send Code Hangar couldn't settle by itself: the three ways out. */
export type RecycleStuckDecision = Exclude<RecoveryResolveDecision, "rollback">;

/**
 * The person's three choices for a stuck Recycle Bin send, in plain words.
 * Each one checks again first and never deletes a file (recovery_resolve kinds
 * recycle_put_back, recycle_remove_safety_names, recycle_keep_safety_copies).
 */
export const RECYCLE_STUCK_CHOICES: readonly { decision: RecycleStuckDecision; label: string; help: string }[] = [
  {
    decision: "recycle_put_back",
    label: "Put files back in the project",
    help: "Puts back each file Windows removed instead of sending, from Code Hangar's safety copy. Nothing is replaced and nothing is deleted."
  },
  {
    decision: "recycle_remove_safety_names",
    label: "Remove the extra safety copies",
    help: "Removes Code Hangar's safety copy of each file that is safe in the Recycle Bin or the project. A file's only copy is never removed."
  },
  {
    decision: "recycle_keep_safety_copies",
    label: "Keep the safety copies and continue",
    help: "Leaves every safety copy in its folder as your own copy and turns file actions back on. Nothing is deleted."
  }
];

/**
 * True when a send is stuck: the person already checked once in this session,
 * or the send itself recorded that it couldn't prove where every file went.
 */
export function recycleSendIsStuck(operations: readonly RecoveryOperation[], checkedOnce: boolean): boolean {
  return operations.some((operation) => operation.kind === "recycle" && (checkedOnce || Boolean(operation.error)));
}

/**
 * Screen 9: at start-up, after a Review & clean delete or Recycle Bin send was
 * interrupted. The only choices are to check what happened or to decide later.
 * Checking never deletes any more, never sends any more and never brings a
 * deleted file back; it only records what it finds.
 */
export function InterruptedDeleteDialog({
  operations,
  targetName,
  showTechnical,
  checking,
  onCheck,
  onLater,
  checkedOnce = false,
  onRecycleChoice
}: {
  /** The unfinished operations; every one is a Review & clean delete kind. */
  operations: RecoveryOperation[];
  /** The project or folder each operation was deleting from, by operation id. */
  targetName: (operation: RecoveryOperation) => string;
  showTechnical: boolean;
  checking: boolean;
  onCheck: () => void;
  onLater: () => void;
  /** The person already pressed Check in this session and a send is still open. */
  checkedOnce?: boolean;
  /** Closes a stuck Recycle Bin send with the person's choice. Without it, no choices. */
  onRecycleChoice?: (decision: RecycleStuckDecision) => void;
}) {
  const notices = operations.map((operation) => ({
    operation,
    notice: interruptedDeleteNotice(
      operation.kind as ReviewDeleteOperationKind,
      targetName(operation),
      operation.kind === "recycle" ? null : { done: operation.doneItems, total: operation.totalItems }
    )
  }));
  const allRecycle = notices.every(({ operation }) => operation.kind === "recycle");
  const first = notices[0]?.notice ?? interruptedDeleteNotice("delete_no_backup", "your project");
  const title = allRecycle ? first.title : interruptedDeleteNotice("delete_no_backup", "").title;
  const checkLabel = allRecycle ? first.checkLabel : interruptedDeleteNotice("delete_no_backup", "").checkLabel;
  const stuck = Boolean(onRecycleChoice) && recycleSendIsStuck(operations, checkedOnce);
  // Escape must not decide for the person here: both choices are buttons, and the safe one has the focus.
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(() => undefined);
  return (
    <div className="dialog-backdrop recovery-backdrop" role="presentation">
      <div className="recovery-dialog interrupted-delete-dialog" ref={dialogRef} onKeyDown={onDialogKeyDown} role="dialog" aria-modal="true" aria-labelledby="interrupted-delete-title">
        <div className="recovery-dialog-heading">
          <AlertTriangle size={20} />
          <div>
            <h2 id="interrupted-delete-title">{title.replace(/\.$/, "")}</h2>
            {notices.map(({ operation, notice }) => (
              <p key={operation.id}>
                {notice.body}
                {showTechnical ? ` Reference for support: #${operation.id} · ${operation.kind} · ${operation.status}.` : ""}
              </p>
            ))}
          </div>
        </div>
        <div className="recovery-choice-grid">
          <button
            type="button"
            className="action-button"
            disabled={checking}
            onClick={onCheck}
            data-help="Checks each file of the unfinished action and records where it is. It never deletes any more and never brings deleted files back."
          >
            {checking ? "Checking…" : checkLabel}
          </button>
          <button
            type="button"
            className="secondary-button"
            data-dialog-initial-focus
            disabled={checking}
            onClick={onLater}
            data-help="Nothing changes now. You can keep browsing, but backup, move, restore and delete stay off until you decide. Code Hangar asks again next time it starts."
          >
            {first.laterLabel}
          </button>
        </div>
        {stuck && onRecycleChoice ? (
          <div className="recovery-recycle-choices" role="group" aria-labelledby="recycle-stuck-title">
            <h3 id="recycle-stuck-title">Code Hangar still can't account for every file</h3>
            <p className="muted">
              Before each send, Code Hangar gave every file a safety copy in its own folder. Choose what happens to those copies. Each choice checks again first and never deletes a file.
            </p>
            <div className="recovery-choice-grid">
              {RECYCLE_STUCK_CHOICES.map((choice) => (
                <button
                  key={choice.decision}
                  type="button"
                  className="secondary-button"
                  disabled={checking}
                  onClick={() => onRecycleChoice(choice.decision)}
                  data-help={choice.help}
                >
                  {choice.label}
                </button>
              ))}
            </div>
          </div>
        ) : null}
        <p className="recovery-footnote">
          Code Hangar never finishes an interrupted delete by itself, and it can't bring deleted files back. Files sent to the Recycle Bin stay there until you restore them or empty it.
        </p>
      </div>
    </div>
  );
}

export default InterruptedDeleteDialog;
