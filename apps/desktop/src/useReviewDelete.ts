import { useCallback, useEffect, useRef, useState, type MutableRefObject } from "react";

import type { PendingProjectRemoval } from "./removeProjectDialog";
import type { RemovalAfterDeleteOps } from "./reviewDeleteRemoval";
import type { ReviewDeleteResultContext } from "./reviewDeleteFlow";
import type {
  DeleteSummary,
  MutationActivityLog,
  OperationPlan,
  RecoveryOperation,
  RecoveryPending,
  ReviewDeleteOperationKind
} from "./types";
import type { DeleteFilesTarget } from "./views/DeleteFilesDialog";

// Review & clean › Delete, as App holds it. The dialog and
// the delete flow are lazy; this module only keeps what App needs between
// renders: which check the open dialog is about, the last result, and a
// Remove… hand-off waiting for its check. It never sets the page's backup for
// moving (mutationBackupId) or the last move: a delete's backup stays inside
// the dialog, so the post-backup and post-move moments never fire for it.

export const REVIEW_DELETE_OPERATION_KINDS: readonly ReviewDeleteOperationKind[] = ["delete_after_backup", "delete_no_backup", "recycle"];

export function isReviewDeleteKind(kind: string): kind is ReviewDeleteOperationKind {
  return (REVIEW_DELETE_OPERATION_KINDS as readonly string[]).includes(kind);
}

/** The interrupted-delete notice replaces the undo dialog only when every unfinished action is a Review & clean delete. */
export function interruptedDeletesOnly(state: RecoveryPending | null): boolean {
  return Boolean(state?.pending && state.operations.length > 0 && state.operations.every((operation) => isReviewDeleteKind(operation.kind)));
}

/** True when some unfinished action is a delete: those are only checked, never undone. */
export function hasInterruptedDelete(state: RecoveryPending | null): boolean {
  return Boolean(state?.pending && state.operations.some((operation) => isReviewDeleteKind(operation.kind)));
}

function lastSegment(path: string): string {
  const trimmed = path.replace(/[\\/]+$/u, "");
  return trimmed.split(/[\\/]/u).filter(Boolean).at(-1) ?? trimmed;
}

/**
 * The name the start-up notice shows for an unfinished delete: the folder its own record
 * names (Past actions), never a guess from an id. Unknown reads "your project".
 */
export function interruptedDeleteTargetName(operation: Pick<RecoveryOperation, "id">, activity: MutationActivityLog | null): string {
  const record = activity?.operations.find((candidate) => candidate.id === operation.id)?.reviewDelete;
  const name = record?.targetRoot ? lastSegment(record.targetRoot) : "";
  return name || "your project";
}

/** What the dialog is about, taken from the check itself. */
export function deleteTargetFromPlan(plan: OperationPlan): DeleteFilesTarget {
  const kind = plan.target.kind === "project" ? "project" : plan.target.kind === "file" ? "file" : "folder";
  return {
    name: plan.target.displayName || lastSegment(plan.target.path) || plan.target.path,
    kind,
    path: plan.target.path
  };
}

export interface ReviewDeleteSession {
  plan: OperationPlan;
  target: DeleteFilesTarget;
}

export interface LastReviewDelete {
  summary: DeleteSummary;
  context: ReviewDeleteResultContext;
  /** The check it was about: a new check or another target clears the card. */
  planId: string;
}

export interface ReviewDeleteHost {
  /** The cleanup check on screen in Review & clean (activeOperationPlan). */
  plan: OperationPlan | null;
  mutationBusy: boolean;
  pendingRemovalRef: MutableRefObject<PendingProjectRemoval | null>;
  setPendingRemovalNotice: (pending: PendingProjectRemoval | null) => void;
  removalOps: Omit<RemovalAfterDeleteOps, "clearPending">;
  setMutationBusy: (busy: boolean) => void;
  setLastMutationStep: (step: "delete") => void;
  setMutationMessage: (message: string | null) => void;
  setStatusText: (message: string) => void;
  /** Recovery history, the sidebar, the project list and the unfinished-action check. */
  refreshAfterDelete: () => Promise<void>;
}

/**
 * The one hook App calls for Review & clean › Delete. The dialog's own state
 * (mode, tick, backup) lives in the dialog; App keeps the session open across
 * route changes, and the dialog can't be closed while it runs.
 */
export function useReviewDelete(host: ReviewDeleteHost) {
  const hostRef = useRef(host);
  hostRef.current = host;
  const [session, setSession] = useState<ReviewDeleteSession | null>(null);
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const [lastRun, setLastRun] = useState<LastReviewDelete | null>(null);
  // A Remove… that chose "Delete them…" opens the dialog once its check is ready.
  const armedProjectRef = useRef<number | null>(null);

  const open = useCallback((plan: OperationPlan | null = hostRef.current.plan) => {
    const current = hostRef.current;
    if (!plan) {
      current.setLastMutationStep("delete");
      current.setMutationMessage("Run the cleanup check first. Nothing was deleted.");
      return false;
    }
    if (current.mutationBusy) {
      current.setLastMutationStep("delete");
      current.setMutationMessage("Wait for the current action to finish. Nothing was deleted.");
      return false;
    }
    if (sessionRef.current) return false;
    setSession({ plan, target: deleteTargetFromPlan(plan) });
    return true;
  }, []);

  const close = useCallback((note: string | null) => {
    setSession(null);
    if (note) {
      hostRef.current.setLastMutationStep("delete");
      hostRef.current.setMutationMessage(note);
    }
  }, []);

  const finished = useCallback(async (summary: DeleteSummary, context: ReviewDeleteResultContext) => {
    const opened = sessionRef.current;
    setSession(null);
    const current = hostRef.current;
    // The start command has returned, so nothing runs any more. The dialog
    // reports its result while still showing progress and is closed here, so
    // it can't clear the busy state itself.
    current.setMutationBusy(false);
    current.setLastMutationStep("delete");
    current.setMutationMessage(null);
    // The result wording and the Remove… follow-up load with the dialog, not
    // with the main window.
    let removedFrom: string | null = context.removedFrom ?? null;
    try {
      const { finishRemovalAfterDelete, reviewDeleteStatusLine } = await import("./reviewDeleteRemoval");
      current.setStatusText(reviewDeleteStatusLine(summary));
      if (opened) {
        const removal = await finishRemovalAfterDelete(current.pendingRemovalRef.current, opened.plan.target, summary, {
          ...current.removalOps,
          clearPending: () => {
            hostRef.current.pendingRemovalRef.current = null;
            hostRef.current.setPendingRemovalNotice(null);
          }
        });
        if (removal.kind === "finished") removedFrom = removal.removedFrom;
      }
    } catch {
      // Only the follow-up failed to load: the delete itself is recorded, the
      // project stays listed and a waiting Remove… keeps waiting.
      current.setStatusText("Review & clean shows what the delete did.");
    }
    if (opened) setLastRun({ summary, context: { ...context, removedFrom }, planId: opened.plan.planId });
    // The delete is recorded whatever the screens show next; a failed refresh
    // never changes what the result card says.
    try {
      await hostRef.current.refreshAfterDelete();
    } catch {
      // Each refresh reports its own failure.
    }
  }, []);

  const dismissResult = useCallback(() => setLastRun(null), []);

  const armAfterCheck = useCallback((projectId: number) => {
    armedProjectRef.current = projectId;
  }, []);

  const disarm = useCallback(() => {
    armedProjectRef.current = null;
  }, []);

  // A new check, or another target, clears the last result card.
  const planId = host.plan?.planId ?? null;
  useEffect(() => {
    setLastRun((current) => (current && current.planId !== planId ? null : current));
  }, [planId]);

  // The Remove… hand-off: open the dialog once, when the whole-project check is ready.
  const plan = host.plan;
  const busy = host.mutationBusy;
  useEffect(() => {
    const armed = armedProjectRef.current;
    if (armed === null || !plan || busy) return;
    if (plan.target.kind !== "project" || plan.target.nodeId !== armed || plan.planStale) return;
    armedProjectRef.current = null;
    open(plan);
  }, [plan, busy, open]);

  return { session, lastRun, open, close, finished, dismissResult, armAfterCheck, disarm };
}
