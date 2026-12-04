import { lazy, Suspense, useEffect, useId, useMemo, useRef, useState } from "react";
import { AlertTriangle, Archive, ArchiveRestore, CheckCircle2, ChevronDown, ChevronUp, Copy, FolderInput, HardDrive, History, RefreshCcw, Shield, Trash2 } from "lucide-react";
import type { MouseEvent as ReactMouseEvent } from "react";
import type { ContextMenuItem } from "../ContextMenu";
import { ConceptHelp } from "../BeginnerHelp";
import { Term } from "../Term";
import { TERM_HELP } from "../termHelp";
import { BackendMessageDetails } from "../BackendMessageDetails";
import { backendErrorLine } from "../backendMessage";
import type { CapabilityCheckState } from "../capabilityPresentation";
import { PERMANENTLY_DELETED_STATUSES } from "../finalRemoveHandled";
import type {
  FinalRemoveBatchPreview,
  FinalRemoveBatchProgress,
  FinalRemoveBatchResult,
  FinalRemoveProjectPreview,
  FinalRemoveScope,
  FinalRemoveVolumeImpact,
  MutationActivityBackup,
  MutationActivityItem,
  MutationActivityLog,
  MutationActivityOperation,
  MutationRestorableEntries,
  MutationStoredEntry,
  PersistedAppRemoval,
  ProjectSummary,
  RecycleItemStatus,
  RecycleStatusCount,
  RestorableEntriesScope,
  ReviewDeleteOperationKind
} from "../types";
import { displayLocalPath, formatBytes, formatOptionalBytes, formatTimestamp } from "../ui";
import { RecoveryActivityControls, useRecoveryActivityPages } from "./RecoveryActivityPages";
import { PreviousVersions } from "./project-center/PreviousVersions";
import { UnlinkedPreviousVersions } from "./UnlinkedPreviousVersions";
import { linkHoldPassWords as connectorLinkHoldPassWords } from "./linkHoldPastActions";
import {
  finalRemoveItemCount,
  finalRemovePhaseLabel,
  finalRemoveQualityLabel,
  finalRemoveResultStatusLabel,
  recordedBackendMessage
} from "./FinalRemoveReviewDialog";

// Delete backup… loads on demand, so neither edition's main bundle carries it.
const DeleteBackupDialog = lazy(() => import("./DeleteBackupDialog").then((module) => ({ default: module.DeleteBackupDialog })));

const RECOVERY_PREVIEW_LIMIT = 3;
const TECHNICAL_ACTIVITY_LIMIT = 30;
export const RECOVERY_REFRESH_CONFIRM_MS = 2_000;
/** setTimeout cannot wait longer than this; later expiries re-check on the next render. */
const MAX_TIMER_MS = 2_147_000_000;

/** Stored-entry statuses whose copy has left the recovery folder: restored, or deleted permanently. */
const LEFT_RECOVERY_FOLDER_STATUSES = new Set(["restored", "restore_content_mismatch", ...PERMANENTLY_DELETED_STATUSES]);

const RESTORE_PAUSED_DETAIL = "Code Hangar can't confirm how the last permanent delete ended. Don't start it again. "
  + "Restore and Delete permanently stay off until the check finishes: press Refresh to check again. "
  + "The details are at the bottom of this page.";
const RESTORE_PAUSED_HELP = "Paused until Code Hangar knows how the last permanent delete ended. See the note at the top of this page.";

export type RecoveryRestoreAllOutcome = "restored" | "conflict" | "notStarted" | "unknown" | "notTried";

export interface RecoveryRestoreAllItem {
  entryId: number;
  path: string;
  outcome: RecoveryRestoreAllOutcome;
  detail?: string | null;
}

export interface RecoveryRestoreAllGroup {
  label: string;
  /** How many of the group's files in the recovery folder this page shows. */
  shownOnPage: number;
  /** Read-only backend query for the group's files on every page, not only this one. */
  scope: RestorableEntriesScope;
  /** The Recovery page's grouping rule: a nested project's files are their own group. */
  belongs: (entry: Pick<MutationStoredEntry, "originalPath" | "operationId">) => boolean;
}

export interface RecoveryRestoreAllProgress {
  label: string;
  done: number;
  total: number;
  stopping: boolean;
}

export interface RecoveryRestoreAllResult {
  label: string;
  total: number;
  summary: string;
  items: RecoveryRestoreAllItem[];
}

export function RecoveryView({
  mutationAvailable,
  mutationCapabilityCheck = "ready",
  mutationMessage,
  mutationActivity,
  historyPage = 1,
  historyLoading = false,
  historyError = null,
  onHistoryPageChange,
  mutationBusy,
  finalRemoveExecutionUnknown,
  finalRemoveProgress,
  finalRemoveJobId,
  finalRemoveBatchId,
  finalRemovePreview,
  finalRemovePreviewLoading,
  finalRemoveUnavailableReason,
  finalRemoveResult,
  advancedMode,
  projects,
  appRemovals,
  restoreAppRemoval,
  refreshMutationActivity,
  runMutationRestore,
  runMutationRestoreElsewhere,
  runMutationRestoreAll,
  countRestorableFiles,
  restoreAllProgress = null,
  restoreAllResult = null,
  onStopRestoreAll,
  onDismissRestoreAll,
  restoreRowOutcomes,
  onReviewFinalRemove,
  onStopFinalRemoveBatch,
  onDiscoverProjects,
  onOpenReview,
  focusPath = null,
  onClearFocus,
  loadRecycleStatus,
  onOpenBackupFolder,
  onOpenRecycleBin,
  currentFile,
  onFileHistoryMutated,
  setStatusText,
  onRowMenu,
  onCopyPath
}: {
  /** Right-click on a file in the recovery folder (menu review, 20 Nov: no menu before). */
  onRowMenu?: (event: ReactMouseEvent<HTMLElement>, label: string, items: ContextMenuItem[]) => void;
  onCopyPath?: (path: string) => void;
  mutationAvailable: boolean;
  mutationCapabilityCheck?: CapabilityCheckState;
  mutationMessage: string | null;
  mutationActivity: MutationActivityLog | null;
  historyPage?: number;
  historyLoading?: boolean;
  historyError?: { cause: unknown } | null;
  onHistoryPageChange?: (direction: "newer" | "older") => void;
  mutationBusy: boolean;
  finalRemoveExecutionUnknown: boolean;
  finalRemoveProgress: FinalRemoveBatchProgress | null;
  finalRemoveJobId: string | null;
  finalRemoveBatchId: string | null;
  finalRemovePreview: FinalRemoveBatchPreview | null;
  finalRemovePreviewLoading: boolean;
  finalRemoveUnavailableReason: string | null;
  finalRemoveResult: FinalRemoveBatchResult | null;
  advancedMode: boolean;
  projects: ProjectSummary[];
  appRemovals: PersistedAppRemoval[];
  restoreAppRemoval: (id: string, projectName: string) => Promise<void>;
  refreshMutationActivity: () => Promise<boolean>;
  runMutationRestore: (entryId: number, originalPath?: string) => void;
  runMutationRestoreElsewhere: (entryId: number, originalPath?: string) => void;
  runMutationRestoreAll?: (group: RecoveryRestoreAllGroup) => void;
  /** Read-only: lists a group's files on every page, so Restore all can show its real total. */
  countRestorableFiles?: (scope: RestorableEntriesScope) => Promise<MutationRestorableEntries>;
  restoreAllProgress?: RecoveryRestoreAllProgress | null;
  restoreAllResult?: RecoveryRestoreAllResult | null;
  onStopRestoreAll?: () => void;
  onDismissRestoreAll?: () => void;
  /** The latest restore result of each file (entry id), from Restore or Restore all. */
  restoreRowOutcomes?: ReadonlyMap<number, RecoveryRestoreAllOutcome>;
  onReviewFinalRemove: (scope: FinalRemoveScope) => void;
  onStopFinalRemoveBatch: () => void | Promise<void>;
  onDiscoverProjects: () => void;
  onOpenReview?: () => void;
  focusPath?: string | null;
  onClearFocus?: () => void;
  /**
   * Read-only: where the items of one Recycle Bin send are now, for the live
   * chips in Past actions (`api.mutationRecycleStatus`). Without it, no chips.
   */
  loadRecycleStatus?: (operationId: number) => Promise<RecycleStatusCount[]>;
  /** Opens a backup's folder in File Explorer (`api.mutationBackupFolderReveal`); the folder comes from Code Hangar's records. */
  onOpenBackupFolder?: (backupId: number) => void | Promise<void>;
  /** Opens the Windows Recycle Bin (`api.mutationRecycleBinOpen`). */
  onOpenRecycleBin?: () => void | Promise<void>;
  currentFile?: { nodeId: number; displayName: string } | null;
  onFileHistoryMutated: (nodeId: number) => void | Promise<void>;
  setStatusText: (value: string) => void;
}) {
  const [showHistoryEntries, setShowHistoryEntries] = useState(false);
  const [showRestoredInResult, setShowRestoredInResult] = useState(false);
  const [deleteSectionOpen, setDeleteSectionOpen] = useState(false);
  const [, setExpiryTick] = useState(0);
  const historyHeadingRef = useRef<HTMLHeadingElement>(null);
  const focusedRowRef = useRef<HTMLDivElement>(null);
  const finalCleanupRef = useRef<HTMLDetailsElement>(null);
  const previousHistoryPageRef = useRef(historyPage);
  useEffect(() => {
    if (previousHistoryPageRef.current === historyPage) return;
    previousHistoryPageRef.current = historyPage;
    historyHeadingRef.current?.scrollIntoView({ block: "center" });
    historyHeadingRef.current?.focus({ preventScroll: true });
  }, [historyPage]);
  // Re-render when the permanent-delete check expires, so "Check again" appears on time.
  useEffect(() => {
    if (!finalRemovePreview) return;
    const remaining = Date.parse(finalRemovePreview.expiresAt) - Date.now();
    if (!Number.isFinite(remaining) || remaining <= 0) return;
    const timer = window.setTimeout(() => setExpiryTick((tick) => tick + 1), Math.min(remaining + 50, MAX_TIMER_MS));
    return () => window.clearTimeout(timer);
  }, [finalRemovePreview]);
  const historyPager = onHistoryPageChange && (historyPage > 1 || mutationActivity?.storedEntriesNextBeforeId != null) ? (
    <nav className="recovery-history-pagination" aria-label="Pages of files in Recovery" aria-busy={historyLoading}>
      <button type="button" className="secondary-button" disabled={historyPage <= 1 || historyLoading || mutationBusy} onClick={() => onHistoryPageChange("newer")} data-help="Show the previous page, with newer files. Nothing changes.">Newer files</button>
      <span role="status">{historyLoading ? "Loading…" : `Page ${historyPage} · ${recoveryFileCount(mutationActivity?.storedEntries.length ?? 0)}`}</span>
      <button type="button" className="secondary-button" disabled={mutationActivity?.storedEntriesNextBeforeId == null || historyLoading || mutationBusy} onClick={() => onHistoryPageChange("older")} data-help="Show the next page, with older files. Each page lists up to 80 files. Nothing changes.">Older files</button>
    </nav>
  ) : null;
  const canPageActivity = mutationAvailable && mutationCapabilityCheck === "ready" && mutationActivity?.enabled === true;
  const actions = useRecoveryActivityPages("operations", mutationActivity, canPageActivity);
  const backups = useRecoveryActivityPages("backups", mutationActivity, canPageActivity);
  const [deletingBackup, setDeletingBackup] = useState<MutationActivityBackup | null>(null);
  const [showAllAppRemovals, setShowAllAppRemovals] = useState(false);
  const [showTechnicalActivity, setShowTechnicalActivity] = useState(false);
  const [restoringAppRemovalId, setRestoringAppRemovalId] = useState<string | null>(null);
  const [refreshState, setRefreshState] = useState<"idle" | "loading" | "done">("idle");
  // Previous versions kept by Start over that no listed file leads to. While any
  // wait, Recovery isn't empty.
  const [unlinkedInventory, setUnlinkedInventory] = useState<{ key: unknown; count: number | null } | null>(null);
  const unlinkedVersionCount = unlinkedInventory?.key === mutationActivity ? unlinkedInventory.count : null;
  const refreshConfirmed = refreshState === "done" && !historyError && !historyLoading && unlinkedVersionCount != null;
  useEffect(() => {
    if (!refreshConfirmed) return;
    const timer = window.setTimeout(() => setRefreshState("idle"), RECOVERY_REFRESH_CONFIRM_MS);
    return () => window.clearTimeout(timer);
  }, [refreshConfirmed]);
  const entryGroups = useMemo(
    () => groupRecoveryEntries(mutationActivity?.storedEntries ?? [], projects, finalRemovePreview?.projects ?? []),
    [finalRemovePreview?.projects, mutationActivity?.storedEntries, projects]
  );
  const restoreAllOutcomes = useMemo(
    () => new Map((restoreAllResult?.items ?? []).map((item) => [item.entryId, item])),
    [restoreAllResult]
  );
  const summary = useMemo(
    () => mutationActivity ? summarizeRecovery(mutationActivity, appRemovals.length) : null,
    [appRemovals.length, mutationActivity]
  );
  const finalCleanup = useMemo(
    () => finalRemovePreview ? summarizeFinalRemovePreview(finalRemovePreview) : null,
    [finalRemovePreview]
  );
  const finalCleanupEligibleVolumeIds = useMemo(() => {
    if (!finalRemovePreview) return new Set<string>();
    const heldByTopology = new Map<string, FinalRemoveBatchPreview["objects"]>();
    for (const object of finalRemovePreview.objects) {
      if (object.lifecycle !== "held") continue;
      const members = heldByTopology.get(object.topologyGroupId) ?? [];
      members.push(object);
      heldByTopology.set(object.topologyGroupId, members);
    }
    const safeTopologyIds = new Set(finalRemovePreview.eligibleTopologyGroupIds.filter((topologyGroupId) => {
      const members = heldByTopology.get(topologyGroupId) ?? [];
      return members.length > 0 && members.every((object) => (
        object.eligibility === "ready" || object.eligibility === "needsArchiveV2"
      ));
    }));
    return new Set(finalRemovePreview.objects
      .filter((object) => object.lifecycle === "held" && safeTopologyIds.has(object.topologyGroupId))
      .map((object) => object.heldVolumeId));
  }, [finalRemovePreview]);
  const focusKey = focusPath ? normalizeLocalPath(focusPath) : null;
  const focusedGroupKey = focusKey
    ? entryGroups.find((group) => [...group.held, ...group.done].some((entry) => normalizeLocalPath(entry.originalPath) === focusKey))?.key ?? null
    : null;
  const focusedCleanupGroupId = focusKey
    ? finalRemovePreview?.projects.find((project) => pathIsInside(focusKey, normalizeLocalPath(project.originalRoot)))?.groupId ?? null
    : null;
  useEffect(() => {
    if (!focusKey) return;
    focusedRowRef.current?.scrollIntoView({ block: "center" });
  }, [focusKey, focusedGroupKey, focusedCleanupGroupId]);
  const actionItems = actions.log?.items ?? [];
  const visibleOperations = recoveryPreviewItems(actions.log?.operations ?? [], actions.expanded);
  // Live Recycle Bin chips: where the items of each Recycle Bin send listed here
  // are now. Read-only. Checked again on every refresh of Recovery and whenever
  // Code Hangar's window comes back to the front (after restoring from the
  // Recycle Bin in File Explorer, for example). The last answer stays on screen
  // while the next check runs, and nothing is checked while a file action runs.
  const recycleCheckIds = recycleSendsToCheck(visibleOperations).join(",");
  const [recycleStatuses, setRecycleStatuses] = useState<ReadonlyMap<number, RecycleChipState>>(() => new Map());
  const [recycleCheckRound, setRecycleCheckRound] = useState(0);
  const recycleLoaderRef = useRef(loadRecycleStatus);
  useEffect(() => {
    recycleLoaderRef.current = loadRecycleStatus;
  }, [loadRecycleStatus]);
  const canCheckRecycleBin = Boolean(loadRecycleStatus);
  useEffect(() => {
    if (!canCheckRecycleBin) return;
    const checkAgain = () => setRecycleCheckRound((round) => round + 1);
    window.addEventListener("focus", checkAgain);
    return () => window.removeEventListener("focus", checkAgain);
  }, [canCheckRecycleBin]);
  useEffect(() => {
    const load = recycleLoaderRef.current;
    if (!load || mutationBusy || !recycleCheckIds) return;
    let stopped = false;
    void (async () => {
      for (const operationId of recycleCheckIds.split(",").map(Number)) {
        const next = await readRecycleChipState(operationId, load);
        if (stopped) return;
        setRecycleStatuses((current) => new Map(current).set(operationId, next));
      }
    })();
    return () => {
      stopped = true;
    };
  }, [canCheckRecycleBin, mutationActivity, mutationBusy, recycleCheckIds, recycleCheckRound]);
  const openInExplorer = (open: () => void | Promise<void>, action: string) => {
    void openFromRecovery(open, action, setStatusText);
  };
  const visibleBackups = recoveryPreviewItems(backups.log?.backups ?? [], backups.expanded);
  const visibleAppRemovals = recoveryPreviewItems(appRemovals, showAllAppRemovals);
  const hasRecoveryRecords = recoveryHasRecords(mutationActivity, appRemovals.length);
  const emptyState = recoveryEmptyState(mutationAvailable, mutationCapabilityCheck);
  const finalRemovePreviewExpired = Boolean(finalRemovePreview && Date.parse(finalRemovePreview.expiresAt) <= Date.now());
  const finalCleanupSelectedObjects = finalCleanup ? finalCleanup.ready + finalCleanup.needsArchiveV2 : 0;
  const capacityBlockedObjects = finalRemovePreview?.objects.filter((object) => (
    object.lifecycle === "held" && object.eligibility === "blocked" && object.reasonCode === "capacityBlocked"
  )).length ?? 0;
  const finalCleanupCapacityExceeded = Boolean(finalRemovePreview && (
    !Number.isSafeInteger(finalRemovePreview.maxDeleteObjects)
    || finalRemovePreview.maxDeleteObjects < 0
    || finalCleanupSelectedObjects > finalRemovePreview.maxDeleteObjects
    || capacityBlockedObjects > 0
  ));
  const persistedCleanupCanStop = Boolean(finalRemoveExecutionUnknown && finalRemoveJobId && finalRemoveBatchId);
  const persistedCleanupDeletionStarted = finalRemoveProgress?.phase === "parentDisposition"
    || finalRemoveProgress?.phase === "deleting"
    || finalRemoveProgress?.phase === "cleaningDirs"
    || finalRemoveProgress?.phase === "finished";
  const persistedCleanupStopPending = finalRemoveProgress?.phase === "stoppingAfterCurrentTopologyGroup";
  // Every page's files: Delete permanently acts on all of them, not this page's.
  const heldEntryCount = summary ? recoveryHeldFilesCount(summary) : 0;
  const hasFinalCleanupRecords = Boolean(finalRemovePreview?.projects.length);
  const showFinalCleanup = shouldShowFinalCleanup(
    heldEntryCount,
    finalRemovePreview,
    finalRemovePreviewLoading,
    finalRemoveUnavailableReason,
    finalRemoveExecutionUnknown || Boolean(finalRemoveResult),
    mutationAvailable
  );
  // Permanent delete sits last and closed. It opens by itself only when something
  // there needs the person: an unfinished delete, a fresh result, or a request that
  // brought them here.
  const deleteSectionMustShow = finalRemoveExecutionUnknown
    || Boolean(finalRemoveResult)
    || Boolean(focusKey);
  const nothingToRecover = Boolean(
    mutationActivity
    && historyPage === 1
    && !historyError
    && !historyLoading
    && !hasRecoveryRecords
    && !hasFinalCleanupRecords
    && !finalRemoveExecutionUnknown
    && !finalRemoveResult
    && !showFinalCleanup
    && unlinkedVersionCount === 0
  );
  const canRestore = mutationAvailable && !mutationBusy;
  // Recovery lists 80 files a page. When this is the only page, each group's count
  // is its real total; otherwise Restore all counts the files on every page first.
  const pageShowsEveryFile = historyPage <= 1 && mutationActivity?.storedEntriesNextBeforeId == null;
  // When every page's restorable total (same refresh) equals this page's held
  // files, the other pages hold only restored or deleted files, so each group's
  // count here is already its real Restore all total: nothing to count.
  const pageShowsEveryRestorableFile = pageShowsEveryFile
    || (summary?.heldFilesTotal != null && summary.heldFilesTotal === summary.heldFiles);
  // With more pages, each group's Restore all button shows its real total: one
  // read-only count per group on this page, kept until Recovery refreshes (a new
  // list) and never run while a file action is running.
  const [restoreAllTotals, setRestoreAllTotals] = useState<RestoreAllTotals>(() => ({ activity: null, totals: new Map() }));
  const knownRestoreAllTotals = restoreAllTotals.activity === mutationActivity ? restoreAllTotals.totals : null;
  const finalRemovePreviewProjects = finalRemovePreview?.projects;
  // What Restore all covers for each group with files to restore (group key → target).
  const restoreAllTargets = useMemo(() => {
    const targets = new Map<string, RestoreAllTarget>();
    if (!runMutationRestoreAll) return targets;
    for (const group of entryGroups) {
      if (group.held.length === 0) continue;
      const target = restoreAllScopeForGroup(group, projects, finalRemovePreviewProjects ?? []);
      targets.set(group.key, { ...target, key: restoreAllTotalKey(group.key, target.scope) });
    }
    return targets;
  }, [entryGroups, finalRemovePreviewProjects, projects, runMutationRestoreAll]);
  // Keys already counted or being counted for this list, so each group is asked once.
  const restoreAllRequestedRef = useRef<{ activity: MutationActivityLog | null; keys: Set<string> }>({ activity: null, keys: new Set() });
  useEffect(() => {
    if (!countRestorableFiles || !mutationActivity || pageShowsEveryRestorableFile || !canRestore) return;
    const requested = restoreAllRequestedRef.current.activity === mutationActivity
      ? restoreAllRequestedRef.current
      : (restoreAllRequestedRef.current = { activity: mutationActivity, keys: new Set() });
    const missing = [...restoreAllTargets.values()].filter((target) => !requested.keys.has(target.key));
    if (missing.length === 0) return;
    for (const target of missing) requested.keys.add(target.key);
    let stopped = false;
    const pending = new Set(missing.map((target) => target.key));
    void (async () => {
      for (const target of missing) {
        if (stopped) return;
        const total = await countRestoreAllFiles(target, countRestorableFiles);
        if (stopped) return;
        pending.delete(target.key);
        setRestoreAllTotals((current) => {
          const totals = new Map(current.activity === mutationActivity ? current.totals : []);
          totals.set(target.key, total);
          return { activity: mutationActivity, totals };
        });
      }
    })();
    return () => {
      stopped = true;
      // Counts that didn't finish are asked again next time.
      for (const key of pending) requested.keys.delete(key);
    };
  }, [canRestore, countRestorableFiles, mutationActivity, pageShowsEveryRestorableFile, restoreAllTargets]);
  // While a disabled Restore button is shown, its hover help says why it's off.
  const restoreOffReason = restoreDisabledReason({
    mutationAvailable,
    mutationBusy,
    executionUnknown: finalRemoveExecutionUnknown,
    check: mutationCapabilityCheck
  });
  // A Restore button that is off stays focusable (aria-disabled) and points to its
  // reason, so keyboard and screen-reader users hear why it is off.
  const restoreReasonId = useId();
  const restoreOffProps = restoreOffReason
    ? { "aria-disabled": true as const, "aria-describedby": restoreReasonId }
    : {};
  // Deleting an unlinked previous version touches only Code Hangar's own saved copy,
  // but it still waits for other file actions and for the capability check.
  const unlinkedDeleteOffReason = mutationAvailable && !mutationBusy
    ? null
    : mutationCapabilityCheck !== "ready"
      ? "Delete stays off until Code Hangar can check what this version can do."
      : !mutationAvailable
        ? "This version of Code Hangar doesn't include file actions."
        : "Wait for the current file action to finish.";
  const showFinalCleanupDetails = () => {
    setDeleteSectionOpen(true);
    finalCleanupRef.current?.scrollIntoView({ block: "start" });
    finalCleanupRef.current?.querySelector("summary")?.focus({ preventScroll: true });
  };
  const refreshHistory = async () => {
    setRefreshState("loading");
    try {
      const refreshed = await refreshMutationActivity();
      setRefreshState(refreshed ? "done" : "idle");
    } catch {
      setRefreshState("idle");
    }
  };
  const restoreAppListing = async (removal: PersistedAppRemoval) => {
    setRestoringAppRemovalId(removal.id);
    try {
      await restoreAppRemoval(removal.id, removal.projectName);
    } finally {
      setRestoringAppRemovalId(null);
    }
  };
  const restoreAllNotRestored = restoreAllResult?.items.filter((item) => item.outcome !== "restored") ?? [];
  const restoreAllRestored = restoreAllResult?.items.filter((item) => item.outcome === "restored") ?? [];
  const historyEntryCount = entryGroups.reduce((total, group) => total + group.done.length, 0);

  return (
    <section className="pane-section compact recovery-view">
      {restoreOffReason ? <span id={restoreReasonId} hidden style={{ display: "none" }}>{restoreOffReason}</span> : null}
      {mutationCapabilityCheck !== "ready" ? (
        <p className="muted help-copy" role="status" data-help="This doesn't mean file actions are missing from this version. Refresh still reloads Recovery; restore and delete stay off until the check works.">
          {recoveryCapabilityNote(mutationCapabilityCheck)}
        </p>
      ) : null}
      {focusPath ? (
        <div className="recovery-focus-banner" role="status">
          <AlertTriangle size={16} aria-hidden="true" />
          <div>
            <strong>You came here from a request to delete a file permanently</strong>
            <span>{displayLocalPath(focusPath)} is highlighted below. Nothing is approved or deleted unless you confirm it here yourself.</span>
          </div>
          {onClearFocus ? (
            <button type="button" className="secondary-button compact" onClick={onClearFocus} data-help="Stop highlighting this file. The request stays open, and nothing changes.">
              Stop highlighting
            </button>
          ) : null}
        </div>
      ) : null}
      {finalRemoveExecutionUnknown ? (
        <div className="recovery-focus-banner recovery-paused-banner" role="status">
          <AlertTriangle size={16} aria-hidden="true" />
          <div>
            <strong>Restoring is paused</strong>
            <span>{RESTORE_PAUSED_DETAIL}</span>
          </div>
          <button
            type="button"
            className="secondary-button compact"
            onClick={showFinalCleanupDetails}
            data-help="Scrolls to the permanent-delete details at the bottom of this page. Nothing changes."
          >
            Show the details
          </button>
        </div>
      ) : summary && hasRecoveryRecords ? (
        <div className="preview-banner" data-help="What you can restore from this page: files in the recovery folder and AI app project lists.">
          {recoveryStatusBanner(summary, { pageShowsEveryFile })}
        </div>
      ) : null}
      {hasRecoveryRecords || historyError || mutationAvailable || mutationCapabilityCheck !== "ready" ? (
        <div className="button-row activity-toolbar">
          <button
            type="button"
            className={`${finalRemovePreviewExpired ? "primary-button" : "secondary-button"} activity-refresh-button`}
            disabled={refreshState === "loading" || (mutationBusy && !finalRemoveExecutionUnknown)}
            data-help={finalRemovePreviewExpired
              ? "The permanent-delete check is more than 5 minutes old. Checks again what can be deleted and reloads Recovery. Nothing changes."
              : "Reloads Recovery: files in the recovery folder, backups, past actions and what can be deleted permanently. Nothing changes."}
            onClick={() => void refreshHistory()}
          >
            <RefreshCcw size={14} className={refreshState === "loading" ? "spin" : ""} />
            <span>{refreshState === "loading" ? "Refreshing…" : finalRemovePreviewExpired ? "Check again" : "Refresh"}</span>
          </button>
          {refreshConfirmed ? (
            <span className="activity-refresh-status" role="status" aria-live="polite"><CheckCircle2 size={14} /> Up to date</span>
          ) : null}
        </div>
      ) : null}
      {historyError ? (
        <p className="mutation-message" role="status">
          {backendErrorLine(historyError.cause, "load Recovery", { next: "Press Refresh to try again." })}
          {mutationActivity && (hasRecoveryRecords ? " Showing the last list that loaded." : " The last history check found no entries.")}
        </p>
      ) : historyLoading && !mutationActivity ? <p role="status">Loading Recovery history…</p> : null}
      {mutationMessage ? <p className="mutation-message" role="status" aria-live="polite" data-help="The result of your last restore, move or permanent delete.">{mutationMessage}</p> : null}
      {restoreAllProgress ? (
        <div className="recovery-restore-all-progress" role="status" aria-live="polite">
          <RefreshCcw size={15} className="spin" aria-hidden="true" />
          <div>
            <strong>Restoring files from {restoreAllProgress.label}…</strong>
            <span>{restoreAllProgress.done} of {recoveryFileCount(restoreAllProgress.total)} done{restoreAllProgress.stopping ? " · stopping after this file" : ""}</span>
          </div>
          {onStopRestoreAll ? (
            <button
              type="button"
              className="secondary-button compact"
              disabled={restoreAllProgress.stopping}
              onClick={onStopRestoreAll}
              data-help="Finishes the file being restored now, then stops. Files not started yet stay in the recovery folder."
            >
              {restoreAllProgress.stopping ? "Stopping…" : "Stop after this file"}
            </button>
          ) : null}
        </div>
      ) : null}
      {restoreAllResult ? (
        <section className="activity-card recovery-restore-all-result" aria-labelledby="recovery-restore-all-heading">
          <div className="activity-card-heading">
            <div>
              <h3 id="recovery-restore-all-heading">Last group restore for {restoreAllResult.label}</h3>
              <p className="muted help-copy">{restoreAllResult.summary}</p>
            </div>
            {onDismissRestoreAll ? (
              <button type="button" className="secondary-button compact" onClick={onDismissRestoreAll} data-help="Hide this result. Files stay where they are now.">
                Close
              </button>
            ) : null}
          </div>
          {restoreAllNotRestored.length > 0 ? (
            <ul className="recovery-restore-all-list">
              {restoreAllNotRestored.map((item) => (
                <li key={item.entryId}>
                  <strong title={displayLocalPath(item.path)}>{displayLocalPath(item.path)}</strong>
                  <span>{restoreAllOutcomeLabel(item.outcome)}</span>
                  {item.detail ? <BackendMessageDetails message={recordedBackendMessage(item.detail)} /> : null}
                </li>
              ))}
            </ul>
          ) : null}
          {restoreAllRestored.length > 0 ? (
            <>
              <button
                type="button"
                className="secondary-button recovery-disclosure-button"
                aria-expanded={showRestoredInResult}
                onClick={() => setShowRestoredInResult((value) => !value)}
                data-help="Show or hide the files restored during this attempt."
              >
                {showRestoredInResult ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
                <span>{showRestoredInResult ? "Hide restored files" : `Show the ${recoveryFileCount(restoreAllRestored.length)} restored`}</span>
              </button>
              {showRestoredInResult ? (
                <ul className="recovery-restore-all-list is-restored">
                  {restoreAllRestored.map((item) => (
                    <li key={item.entryId}>
                      <strong title={displayLocalPath(item.path)}>{displayLocalPath(item.path)}</strong>
                      <span>{restoreAllOutcomeLabel(item.outcome)}</span>
                    </li>
                  ))}
                </ul>
              ) : null}
            </>
          ) : null}
        </section>
      ) : null}
      {nothingToRecover ? (
        <div className="recovery-empty-panel" data-help="Recovery lists files you moved to a recovery folder, backups you made and AI app project lists you removed.">
          <strong>{emptyState.title}</strong>
          <p>{emptyState.detail}</p>
          <div className="recovery-empty-actions" aria-label="Next steps">
            {onOpenReview && mutationAvailable ? (
              <button type="button" className="primary-button" onClick={onOpenReview} data-help="Open Review & clean to check a project and, if you choose, delete its files or move them to a recovery folder. Opening it changes nothing.">
                Open Review &amp; clean
              </button>
            ) : null}
            <button type="button" className="secondary-button" onClick={onDiscoverProjects} data-help="Open Find projects to add the projects your AI apps worked on. Nothing is changed or sent anywhere.">
              Find projects
            </button>
          </div>
        </div>
      ) : null}
      {summary && hasRecoveryRecords ? (
        <div className="recovery-summary-grid" aria-label="Recovery at a glance">
          <div className={`recovery-summary-item ${summary.restorableNow > 0 ? "attention" : "resolved"}`}>
            <ArchiveRestore size={18} aria-hidden="true" />
            <div>
              {summary.heldFilesTotal != null
                ? <span><Term help={TERM_HELP.restorable}>Can be restored</Term></span>
                : <span><Term help={TERM_HELP.restorableThisPage}>Can be restored (this page)</Term></span>}
              <strong>{summary.restorableNow}</strong>
              {summary.appListings > 0 ? <small>{recoveryRestorableSummaryDetail(summary)}</small> : null}
            </div>
          </div>
          <div className="recovery-summary-item resolved">
            <CheckCircle2 size={18} aria-hidden="true" />
            <div>
              {summary.storedRecordsTotal != null && summary.heldFilesTotal != null ? (
                <>
                  <span>Files listed</span>
                  <strong>{summary.storedRecordsTotal}</strong>
                  <small>{summary.storedRecordsTotal === 0 ? "None yet" : `${Math.max(0, summary.storedRecordsTotal - summary.heldFilesTotal)} already restored or deleted`}</small>
                </>
              ) : (
                <>
                  <span>Files on this page</span>
                  <strong>{summary.storedRecords}</strong>
                  <small>{summary.storedRecords === 0 ? "None yet" : `${summary.resolvedStoredRecords} already restored or deleted`}</small>
                </>
              )}
            </div>
          </div>
          <div className="recovery-summary-item">
            <Shield size={18} aria-hidden="true" />
            <div>
              <span>Backups</span>
              <strong>{summary.totalBackups}</strong>
              <small>{summary.totalBackups === 0 ? "None yet" : <>{summary.verifiedBackups} with <Term help={TERM_HELP.checkedCopy}>every copy checked</Term> · separate from <Term help={TERM_HELP.safetyArchive}>safety archives</Term></>}</small>
            </div>
          </div>
          <div className={`recovery-summary-item ${summary.failedActions > 0 ? "attention" : ""}`}>
            <History size={18} aria-hidden="true" />
            <div>
              <span><Term help={TERM_HELP.pastActions}>Past actions</Term></span>
              <strong>{summary.diskActions}</strong>
              <small>{summary.failedActions > 0 ? `${summary.failedActions} failed` : summary.diskActions > 0 ? "Saved on this PC" : "None yet"}</small>
            </div>
          </div>
        </div>
      ) : null}
      {hasRecoveryRecords || historyPage > 1 || currentFile ? (
        <div className="activity-stack">
          {mutationActivity && (mutationActivity.storedEntries.length > 0 || historyPage > 1) ? (
          <section className="activity-card recovery-files-card" data-help="Files you moved to a recovery folder, grouped by project. Restore moves a file back. Code Hangar never overwrites a file that's already there.">
            <div className="heading-with-help">
              <h3 ref={historyHeadingRef} tabIndex={-1}>Files in the recovery folder</h3>
              <ConceptHelp concept="backup" />
            </div>
            <p className="muted help-copy">Restoring to the original folder adds the project back to your list.</p>
            {historyPager}
            <div className="held-group-list">
              {entryGroups.map((group) => {
                const focused = group.key === focusedGroupKey;
                const visibleEntries = showHistoryEntries ? [...group.held, ...group.done] : group.held;
                const groupLabel = advancedMode && group.operationId != null && !group.projectKnown
                  ? `${group.label} · action #${group.operationId}`
                  : group.label;
                // "Restore all 12 files from Payments API" / "… from D:\old\tool" when the project is gone.
                const restoreLabel = group.projectKnown ? group.label : displayLocalPath(parentFolder(group.samplePath));
                const restoreAllTarget = restoreAllTargets.get(group.key);
                const restoreAllCopy = restoreAllButtonCopy({
                  heldOnPage: group.held.length,
                  label: restoreLabel,
                  pageShowsEveryFile: pageShowsEveryRestorableFile,
                  countedTotal: restoreAllTarget ? knownRestoreAllTotals?.get(restoreAllTarget.key) : undefined
                });
                return (
                  <div
                    className={`recovery-entry-group ${group.held.length > 0 ? "has-held" : "is-history"} ${focused ? "is-focused" : ""}`}
                    key={group.key}
                    ref={focused ? focusedRowRef : undefined}
                  >
                    <div className="activity-row compact-row recovery-entry-group-heading" data-help={`Files of ${group.label} that you moved to a recovery folder. Restore puts them back where they were.`}>
                      <div>
                        <strong>{groupLabel}</strong>
                        <span>{storedGroupStatusLabel(group.held.length + group.done.length, group.held.length, pageShowsEveryRestorableFile || !restoreAllTarget ? null : knownRestoreAllTotals?.get(restoreAllTarget.key))}</span>
                        <small>{displayLocalPath(group.samplePath)}</small>
                      </div>
                      {runMutationRestoreAll && restoreAllTarget && (group.held.length > 1 || !pageShowsEveryRestorableFile) ? (
                        <div className="activity-actions">
                          <button
                            type="button"
                            className="secondary-button"
                            {...restoreOffProps}
                            aria-label={restoreAllCopy.ariaLabel}
                            data-help={restoreOffReason ?? "Restores every file of this project in the recovery folder, on every page, one at a time. You see the total before anything starts. A file is skipped if something is already in its place; nothing is overwritten."}
                            onClick={() => restoreOffReason ? undefined : runMutationRestoreAll({
                              label: restoreLabel,
                              shownOnPage: group.held.length,
                              scope: restoreAllTarget.scope,
                              belongs: restoreAllTarget.belongs
                            })}
                          >
                            {restoreAllCopy.text}
                          </button>
                        </div>
                      ) : null}
                    </div>
                    {visibleEntries.map((entry) => {
                      const isHeld = entry.status === "quarantined";
                      // Restore and Restore all both record their latest result per file, so
                      // a conflict stays on its row after the result card is closed.
                      const lastOutcome = !isHeld ? undefined
                        : restoreRowOutcomes?.get(entry.id) ?? restoreAllOutcomes.get(entry.id)?.outcome;
                      const entryFocused = focusKey !== null && normalizeLocalPath(entry.originalPath) === focusKey;
                      const shownPath = displayLocalPath(entry.originalPath);
                      const location = storedEntryLocationLabel(entry, advancedMode);
                      return (
                        <div
                          className={`activity-row stored-entry-row ${isHeld ? "is-held" : "is-resolved"} ${entryFocused ? "is-focused" : ""}`}
                          key={entry.id}
                          onContextMenu={onRowMenu ? (event) => onRowMenu(event, shownPath, [
                            ...(isHeld ? [
                              { id: "restore", label: "Restore", section: "Restore", icon: <ArchiveRestore size={15} />, disabled: !canRestore, disabledReason: restoreOffReason ?? undefined, help: "Moves this file back to where it was. If a file is already there, Code Hangar stops and overwrites nothing.", onSelect: () => void runMutationRestore(entry.id, shownPath) },
                              { id: "restore-elsewhere", label: "Restore to another folder…", icon: <FolderInput size={15} />, disabled: !canRestore, disabledReason: restoreOffReason ?? undefined, help: "Choose another folder. Code Hangar keeps the file's folder structure there and never overwrites a file that's already there.", onSelect: () => void runMutationRestoreElsewhere(entry.id, shownPath) }
                            ] : []),
                            ...(onCopyPath ? [{ id: "copy-path", label: "Copy original path", section: "Copy", icon: <Copy size={15} />, help: "Copy where this file was before it was moved.", onSelect: () => onCopyPath(shownPath) }] : [])
                          ]) : undefined}
                        >
                          <div>
                            <strong title={shownPath}>{shownPath}</strong>
                            {/* Simple view: a file still in the recovery folder needs no status
                                line unless a restore of it didn't work; the group heading and its
                                Restore buttons already say where it is. */}
                            {advancedMode || !isHeld || (lastOutcome && lastOutcome !== "restored") ? (
                              <span>
                                {advancedMode ? `${recoveryStoredEntryStatusLabel(entry.status)} · file #${entry.id}` : recoveryStoredEntryStatusLabel(entry.status)}
                                {lastOutcome && lastOutcome !== "restored" ? ` · ${restoreAllOutcomeLabel(lastOutcome)}` : ""}
                              </span>
                            ) : null}
                            {location ? <small>{location}</small> : null}
                          </div>
                          <div className="activity-actions">
                            <small>{formatOptionalBytes(entry.size)}</small>
                            {isHeld ? (
                              <span className="stored-entry-restore-buttons">
                                <button type="button" className="secondary-button" aria-label={`Restore ${shownPath} to where it was`} {...restoreOffProps} data-help={restoreOffReason ?? "Moves this file back to where it was. If a file is already there, Code Hangar stops and overwrites nothing."} onClick={() => { if (!restoreOffReason) void runMutationRestore(entry.id, shownPath); }}>Restore</button>
                                <button type="button" className="secondary-button compact" aria-label={`Restore to another folder… ${shownPath}`} {...restoreOffProps} data-help={restoreOffReason ?? "Choose another folder. Code Hangar keeps the file's folder structure there and never overwrites a file that's already there."} onClick={() => { if (!restoreOffReason) void runMutationRestoreElsewhere(entry.id, shownPath); }}>Restore to another folder…</button>
                              </span>
                            ) : null}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                );
              })}
            </div>
            {historyEntryCount > 0 ? (
              <button
                type="button"
                className="secondary-button recovery-disclosure-button"
                aria-expanded={showHistoryEntries}
                data-help="Show or hide files that were already restored or deleted permanently. Nothing changes."
                onClick={() => setShowHistoryEntries((value) => !value)}
              >
                {showHistoryEntries ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
                <span>{storedEntryDisclosureLabel(mutationActivity.storedEntries.length, summary?.heldFiles ?? 0, showHistoryEntries)}</span>
              </button>
            ) : null}
            {historyPager && (summary?.heldFiles ?? 0) > 3 ? historyPager : null}
          </section>
          ) : null}

          {appRemovals.length > 0 ? (
            <section className="activity-card" data-help="Projects you removed from their AI apps. Code Hangar backed up each app's project list first, so Restore can put the entry back. No files are restored.">
              <div className="heading-with-help">
                <h3>AI app project lists you can restore</h3>
                <ConceptHelp concept="appLists" />
              </div>
              <p className="muted help-copy">Restore puts the project back on the app&apos;s project list. It restores no files. Reopen the app afterwards to see it.</p>
              {visibleAppRemovals.map((removal) => (
                <div className="activity-row" key={removal.id}>
                  <div>
                    <strong>{removal.projectName}</strong>
                    <span>{removal.records.map((record) => record.app).join(", ") || "AI app"}</span>
                    <small>Removed {formatRemovedAt(removal.removedAtUnix)}</small>
                  </div>
                  <div className="activity-actions">
                    <button
                      type="button"
                      className="secondary-button"
                      {...restoreOffProps}
                      disabled={restoringAppRemovalId !== null}
                      data-help={restoreOffReason ?? "Puts this project back on these apps' project lists, from the backup Code Hangar made. Reopen the app to see it."}
                      onClick={() => { if (!restoreOffReason) void restoreAppListing(removal); }}
                    >
                      {restoringAppRemovalId === removal.id ? "Restoring…" : "Restore"}
                    </button>
                  </div>
                </div>
              ))}
              {appRemovals.length > RECOVERY_PREVIEW_LIMIT ? (
                <button type="button" className="secondary-button recovery-disclosure-button" aria-expanded={showAllAppRemovals} onClick={() => setShowAllAppRemovals((value) => !value)} data-help="Show or hide the rest of the project lists you can restore. Nothing changes.">
                  {showAllAppRemovals ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
                  <span>{showAllAppRemovals ? "Show fewer" : `Show all ${appRemovals.length}`}</span>
                </button>
              ) : null}
            </section>
          ) : null}

          {currentFile ? (
            <section className="recovery-file-history" aria-label={`Previous versions of ${currentFile.displayName}`}>
              <div>
                <span>Open file</span>
                <strong>{currentFile.displayName}</strong>
                <small>Previous versions saved by Code Hangar&apos;s edits. Restoring one saves the current version first.</small>
              </div>
              <PreviousVersions
                nodeId={currentFile.nodeId}
                onFileMutated={onFileHistoryMutated}
                setStatusText={setStatusText}
              />
            </section>
          ) : null}

          {mutationActivity?.operations.length ? (
          <section className="activity-card" data-help="Moves, restores, deletes and Recycle Bin sends Code Hangar has done on this PC. Backups are listed under Backups.">
            <div className="heading-with-help">
              <h3 ref={actions.headingRef} tabIndex={-1}>Past actions</h3>
              <ConceptHelp concept="pastActions" />
            </div>
            <p className="muted help-copy">Moves, restores, deletes and Recycle Bin sends Code Hangar has done. Backups are listed under Backups.</p>
            <RecoveryActivityControls pages={actions} label="actions" enabled={canPageActivity} busy={mutationBusy}
              total={summary?.diskActions ?? mutationActivity.operations.length} count={actions.log?.operations.length ?? 0} previewLimit={RECOVERY_PREVIEW_LIMIT} />
            {visibleOperations.map((operation) => {
              const reviewDelete = isReviewDeleteOperationKind(operation.kind);
              const reviewBackup = operation.kind === "delete_after_backup" ? operation.reviewDelete?.backup ?? null : null;
              // A backup deleted in Recovery has no folder left to open.
              const backupId = reviewBackup && !reviewBackup.deleted ? reviewBackup.id : null;
              const recycleSend = operation.kind === "recycle";
              const openBackup = backupId !== null && onOpenBackupFolder ? () => onOpenBackupFolder(backupId) : null;
              const openRecycleBin = recycleSend && onOpenRecycleBin ? onOpenRecycleBin : null;
              const chips = recycleSend && loadRecycleStatus && recycleSendIsChecked(operation)
                ? recycleChipsView(recycleStatuses.get(operation.id))
                : null;
              return (
                <div className="activity-row" key={operation.id}>
                  <div>
                    <strong>{reviewDelete ? reviewDeleteOperationTitle(operation, projects) : recoveryOperationTitle(operation)}</strong>
                    <span>{advancedMode ? `${recoveryStatusLabel(operation.status)} · action #${operation.id}` : recoveryStatusLabel(operation.status)}</span>
                    {chips}
                    {operation.error ? <BackendMessageDetails className="scan-error" message={recordedBackendMessage(operation.error)} /> : null}
                  </div>
                  {openBackup || openRecycleBin ? (
                    <div className="activity-actions">
                      <small>{recoveryOperationMeta(operation)}</small>
                      {openBackup ? (
                        <button type="button" className="secondary-button" onClick={() => openInExplorer(openBackup, "open the backup folder")} data-help="Opens the folder of the backup that holds these files in File Explorer. Nothing changes.">
                          Open backup folder
                        </button>
                      ) : null}
                      {openRecycleBin ? (
                        <button type="button" className="secondary-button" onClick={() => openInExplorer(openRecycleBin, "open the Recycle Bin")} data-help="Opens the Windows Recycle Bin in File Explorer, where you can restore these items. Nothing changes.">
                          Open Recycle Bin
                        </button>
                      ) : null}
                    </div>
                  ) : (
                    <small>{recoveryOperationMeta(operation)}</small>
                  )}
                </div>
              );
            })}
          </section>
          ) : null}

          {mutationActivity?.backups.length ? (
          <section className="activity-card" data-help="Backups you made in Review & clean: a copy of each file in a folder you chose, each copy checked. Making a backup doesn't change your files.">
            <div className="heading-with-help">
              <h3 ref={backups.headingRef} tabIndex={-1}>Backups</h3>
              <ConceptHelp concept="backup" />
            </div>
            <p className="muted help-copy">{summary?.verifiedBackups ?? 0} of {summary?.totalBackups ?? 0} backup{summary?.totalBackups === 1 ? " has" : "s have"} every copy checked. These are separate from the safety archives that permanent delete keeps.</p>
            <RecoveryActivityControls pages={backups} label="backups" enabled={canPageActivity} busy={mutationBusy}
              total={summary?.totalBackups ?? mutationActivity.backups.length} count={backups.log?.backups.length ?? 0} previewLimit={RECOVERY_PREVIEW_LIMIT} />
            {visibleBackups.map((backup) => (
              <div className="activity-row" key={backup.id}>
                <div>
                  <strong>{displayLocalPath(backup.destination)}</strong>
                  <span>{backupDeleteStateLabel(backup) ?? (advancedMode ? `${backupNameTag(backup.level)} · backup #${backup.id} · ${backup.verified ? "every copy checked" : "not checked"}` : `${backupNameTag(backup.level)} · ${backup.verified ? "every copy checked" : "not checked"}`)}</span>
                  {advancedMode ? <small>List of copied files: {displayLocalPath(backup.manifestPath)}</small> : null}
                </div>
                {onOpenBackupFolder || mutationAvailable ? (
                  <div className="activity-actions">
                    <small>{formatOptionalBytes(backup.totalBytes)} · {formatRecoveryTimestamp(backup.createdAt)}</small>
                    {onOpenBackupFolder ? (
                      <button
                        type="button"
                        className="secondary-button"
                        aria-label={`Open backup folder ${displayLocalPath(backup.destination)}`}
                        onClick={() => openInExplorer(() => onOpenBackupFolder(backup.id), "open the backup folder")}
                        data-help="Opens this backup's folder in File Explorer, so you can copy files back from it. Nothing changes."
                      >
                        Open backup folder
                      </button>
                    ) : null}
                    {mutationAvailable ? (
                      <button
                        type="button"
                        className="secondary-button"
                        disabled={mutationBusy}
                        aria-label={`Delete backup ${displayLocalPath(backup.destination)}`}
                        onClick={() => setDeletingBackup(backup)}
                        data-help={mutationBusy ? "Wait for the current action to finish." : "Shows what deleting this backup means, including whether it holds the only copy of files you deleted. Nothing is deleted until you confirm."}
                      >
                        Delete backup…
                      </button>
                    ) : null}
                  </div>
                ) : (
                  <small>{formatOptionalBytes(backup.totalBytes)} · {formatRecoveryTimestamp(backup.createdAt)}</small>
                )}
              </div>
            ))}
          </section>
          ) : null}

          {advancedMode && actionItems.length ? (
          <section className="activity-card" data-help="Files touched by the past actions on this page, for troubleshooting. It stays closed until you open it.">
            <div className="activity-card-heading">
              <div>
                <h3>Technical details</h3>
                <p className="muted help-copy">Files touched by the actions on this page. You don&apos;t need this to restore anything.</p>
              </div>
              <button type="button" className="secondary-button recovery-disclosure-button compact" aria-expanded={showTechnicalActivity} onClick={() => setShowTechnicalActivity((value) => !value)} data-help="Show or hide the file-by-file record of past actions. Nothing changes.">
                {showTechnicalActivity ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
                <span>{showTechnicalActivity ? "Hide technical details" : technicalActivityDisclosureLabel(actionItems.length)}</span>
              </button>
            </div>
            {showTechnicalActivity && actionItems.length > TECHNICAL_ACTIVITY_LIMIT ? (
              <p className="muted help-copy">Showing the latest {TECHNICAL_ACTIVITY_LIMIT} of {recoveryFileCount(actionItems.length)}.</p>
            ) : null}
            {showTechnicalActivity ? actionItems.slice(0, TECHNICAL_ACTIVITY_LIMIT).map((item) => (
              <div className="activity-row compact-row" key={item.id}>
                <div>
                  <strong>{humanizeIdentifier(item.action)}</strong>
                  <span>{recoveryStatusLabel(item.status)} · action #{item.operationId}</span>
                  <small className="activity-technical-path" title={technicalActivityPathLabel(item)}>{technicalActivityPathLabel(item)}</small>
                  {item.detail ? <BackendMessageDetails className="scan-error" message={recordedBackendMessage(item.detail)} /> : null}
                </div>
                <small>{formatOptionalBytes(item.bytes)}</small>
              </div>
            )) : null}
          </section>
          ) : null}
        </div>
      ) : null}
      <UnlinkedPreviousVersions
        refreshKey={mutationActivity}
        deleteOffReason={unlinkedDeleteOffReason}
        advancedMode={advancedMode}
        onCountChange={setUnlinkedInventory}
        setStatusText={setStatusText}
      />
      {showFinalCleanup ? (
        <details
          ref={finalCleanupRef}
          className="activity-card final-cleanup-card"
          open={deleteSectionOpen || deleteSectionMustShow}
          onToggle={(event) => setDeleteSectionOpen(event.currentTarget.open)}
        >
          <summary className="final-cleanup-summary-toggle" data-help="Show or hide Delete permanently. Opening it deletes nothing.">
            <span className="final-cleanup-eyebrow"><Trash2 size={14} aria-hidden="true" /> Last step, only if you&apos;re sure</span>
            <h2 id="final-cleanup-heading">Delete permanently from the recovery folder</h2>
            <small>{finalCleanupCollapsedHint(finalCleanup, finalRemovePreviewLoading, finalRemoveExecutionUnknown, finalRemoveUnavailableReason, finalRemovePreviewExpired)}</small>
          </summary>
          <div className="final-cleanup-body" aria-labelledby="final-cleanup-heading" role="group">
            <p className="muted help-copy">Only copies already in the <Term help={TERM_HELP.recoveryFolder}>recovery folder</Term> are deleted, never your project. This can&apos;t be undone in Code Hangar. Safety archives and your backup are kept. <ConceptHelp concept="deletePermanently" /></p>
            <p className="muted help-copy">A <Term help={TERM_HELP.safetyArchive}>safety archive</Term> is an extra copy Code Hangar makes and tests before it deletes anything. It keeps using space, and Code Hangar has no way to restore from it.</p>
            {finalRemovePreview && finalRemovePreview.objects.some((object) => object.lifecycle === "held") ? (
              <div className="button-row">
                <button
                  type="button"
                  className="danger-outline final-cleanup-batch-button"
                  disabled={mutationBusy || finalRemovePreviewLoading || finalRemovePreviewExpired}
                  aria-label={`Delete permanently from all projects… (${finalRemovePreview.projects.length} listed${finalCleanupCapacityExceeded ? "; too many items for one permanent delete" : ""})`}
                  data-help="Opens a list of everything that can be deleted, from every project below. Nothing is deleted until you confirm there."
                  onClick={() => onReviewFinalRemove({ kind: "allEligible" })}
                >
                  Delete permanently from all projects…
                </button>
              </div>
            ) : null}
            {!finalRemovePreviewLoading && !finalRemoveExecutionUnknown && summary && summary.heldFiles > 0
              && !(finalRemovePreview?.objects.some((object) => object.lifecycle === "held")) ? (
              <p className="muted help-copy" role="status">
                You can still restore these files above. Code Hangar hasn&apos;t finished checking whether they can be deleted permanently, so that option is hidden for now.
              </p>
            ) : null}

            {finalRemovePreviewLoading ? (
              <p className="final-cleanup-capability" role="status" aria-live="polite"><RefreshCcw size={15} className="spin" /> Checking what can be deleted and how much space it would free…</p>
            ) : null}

            {finalRemoveExecutionUnknown || (!finalRemovePreviewLoading && finalRemoveUnavailableReason) ? (
              <div
                className="final-cleanup-unavailable"
                role={finalRemoveExecutionUnknown ? "region" : "status"}
                aria-label={finalRemoveExecutionUnknown ? "Checking how the last permanent delete ended" : undefined}
              >
                <AlertTriangle size={18} aria-hidden="true" />
                <div>
                  <strong>{finalRemoveExecutionUnknown ? "Checking how the last permanent delete ended" : "Delete permanently isn't available right now"}</strong>
                  <p>{finalRemoveUnavailableReason ?? "Code Hangar can't confirm how the last permanent delete ended yet. Don't start it again. Press Refresh to check."}</p>
                  <p>Your files in the recovery folder stay listed above. Code Hangar won&apos;t try an older, less safe way to delete instead.</p>
                  {finalRemoveExecutionUnknown ? (
                    <>
                      {finalRemoveProgress ? (
                        <p>Last step: {finalRemovePhaseLabel(finalRemoveProgress.phase)} ({finalRemoveProgress.completed} of {finalRemoveItemCount(finalRemoveProgress.total)})</p>
                      ) : null}
                      <details className="final-remove-technical">
                        <summary data-help="Shows the reference numbers of this permanent delete, for support. It changes nothing.">Technical details</summary>
                        <span>Reference for support: {finalRemoveBatchId ?? "not available"} · {finalRemoveJobId ?? "not available"}</span>
                      </details>
                      {persistedCleanupCanStop ? (
                        <button
                          type="button"
                          className="secondary-button danger-outline"
                          disabled={persistedCleanupStopPending}
                          onClick={() => void onStopFinalRemoveBatch()}
                          data-help="Stops the permanent delete at a safe point. Items already deleted can't come back; everything else stays in the recovery folder."
                        >
                          {persistedCleanupStopPending
                            ? "Stop requested…"
                            : !finalRemoveProgress || finalRemoveProgress.phase === "interrupted" || finalRemoveProgress.phase === "finished"
                            ? "Check and stop this delete"
                            : persistedCleanupDeletionStarted
                              ? "Stop after the current group of files"
                              : "Cancel the safety archive step"}
                        </button>
                      ) : (
                        <p>Code Hangar can&apos;t tell yet which permanent delete to stop, so it won&apos;t risk stopping the wrong one. Press Refresh in a moment.</p>
                      )}
                    </>
                  ) : null}
                </div>
              </div>
            ) : null}

            {finalRemovePreview && finalCleanup ? (
              <>
                <div className="final-cleanup-summary" aria-label="What can be deleted permanently">
                  <div className="ready">
                    <Shield size={17} aria-hidden="true" />
                    <span>Can be deleted now</span>
                    <strong>{finalCleanup.ready}</strong>
                    <small>Safety archive checked</small>
                  </div>
                  <div className="needs">
                    <Archive size={17} aria-hidden="true" />
                    <span><Term help={TERM_HELP.needsSafetyArchive}>Needs a safety archive first</Term></span>
                    <strong>{finalCleanup.needsArchiveV2}</strong>
                    <small>{finalCleanup.needsArchiveV2 > 0 ? "Windows will ask for permission once" : "None needed"}</small>
                  </div>
                  <div className="blocked">
                    <AlertTriangle size={17} aria-hidden="true" />
                    <span><Term help={TERM_HELP.mustStay}>Must stay</Term></span>
                    <strong>{finalCleanup.blocked}</strong>
                    <small>{finalCleanup.blockedSubtrees} folder{finalCleanup.blockedSubtrees === 1 ? " stays" : "s stay"} in the recovery folder · see why</small>
                  </div>
                </div>

                {finalCleanupCapacityExceeded ? (
                  <div className="final-cleanup-capacity" role="alert">
                    <AlertTriangle size={18} aria-hidden="true" />
                    <div>
                      <strong>Too many items for one permanent delete</strong>
                      <p>
                        {capacityBlockedObjects > 0
                          ? `${finalRemoveItemCount(capacityBlockedObjects)} ${capacityBlockedObjects === 1 ? "is" : "are"} over the limit. `
                          : `${finalRemoveItemCount(finalCleanupSelectedObjects)} could be deleted. `}
                        {Number.isSafeInteger(finalRemovePreview.maxDeleteObjects) && finalRemovePreview.maxDeleteObjects >= 0
                          ? `The limit is ${finalRemoveItemCount(finalRemovePreview.maxDeleteObjects)} at a time.`
                          : "Code Hangar didn't get a valid limit."}
                      </p>
                      <p>Open the list to see what&apos;s over the limit, then delete one project at a time. Anything over the limit stays in the recovery folder.</p>
                    </div>
                  </div>
                ) : null}

                <div className="final-cleanup-volume-list" aria-label="Space on each drive">
                  {finalRemovePreview.volumes.map((volume) => (
                    <div className="final-cleanup-volume" key={volume.volumeId}>
                      <HardDrive size={16} aria-hidden="true" />
                      <div>
                        <strong>{volume.label}</strong>
                        <span>
                          In the recovery folder now: {formatBytes(volume.heldAllocatedBytes)}
                          {" · "}
                          {finalCleanupEligibleVolumeIds.has(volume.volumeId)
                            ? `Would be freed: about ${formatBytes(volume.projectedReleaseBytes)}`
                            : `Would be freed: ${formatBytes(0)} (nothing on this drive can be deleted yet)`}
                          {" · "}
                          Kept in safety archives (still uses space): {formatBytes(volume.archiveRetainedAllocatedBytes)}
                        </span>
                        <small>{finalRemoveVolumeQualityLabel(volume.quality)}</small>
                      </div>
                    </div>
                  ))}
                </div>

                <div className="final-cleanup-project-list" aria-label="Projects with files in the recovery folder">
                  {finalRemovePreview.projects.map((project) => {
                    const eligible = project.ready + project.needsArchiveV2;
                    const focused = project.groupId === focusedCleanupGroupId;
                    // The accessible name starts with the words on the button, so a
                    // button that only explains why items stay never says "Delete".
                    const actionLabel = eligible > 0 ? "Delete permanently…" : project.blocked > 0 ? "See why they must stay…" : "Nothing to delete";
                    return (
                      <div className={`final-cleanup-project ${focused ? "is-focused" : ""}`} key={project.groupId} ref={focused && !focusedGroupKey ? focusedRowRef : undefined}>
                        <div>
                          <strong>{project.projectName}</strong>
                          <span>{eligible} can be deleted · {project.blocked} must stay</span>
                          <small title={displayLocalPath(project.originalRoot)}>{displayLocalPath(project.originalRoot)}</small>
                        </div>
                        <button
                          type="button"
                          className="secondary-button"
                          disabled={!finalRemoveProjectActionEnabled(project, mutationAvailable, mutationBusy, finalRemovePreviewExpired)}
                          aria-label={`${actionLabel} ${project.projectName}: ${eligible} can be deleted, ${project.blocked} must stay`}
                          data-help={eligible > 0
                            ? "Opens the list of this project's items that can be deleted. Nothing is deleted until you confirm there."
                            : "Shows why this project's items must stay in the recovery folder. Nothing is deleted."}
                          onClick={() => onReviewFinalRemove({ kind: "project", groupId: project.groupId })}
                        >
                          {actionLabel}
                        </button>
                      </div>
                    );
                  })}
                </div>

                {finalRemovePreviewExpired ? (
                  <div className="final-cleanup-expiry is-expired" role="status">
                    <ArchiveRestore size={14} aria-hidden="true" />
                    <span>This check is more than 5 minutes old. Nothing was deleted.</span>
                    <button type="button" className="primary-button compact" disabled={refreshState === "loading"} onClick={() => void refreshHistory()} data-help="Checks again what can be deleted. Nothing is deleted.">
                      Check again
                    </button>
                  </div>
                ) : (
                  <p className="final-cleanup-expiry">
                    <ArchiveRestore size={14} aria-hidden="true" />
                    This check is valid for 5 minutes (until {formatRecoveryTimestamp(finalRemovePreview.expiresAt)}). If a file changes, check again.
                  </p>
                )}
              </>
            ) : null}

            {finalRemoveResult ? (
              <div className={`final-cleanup-last-result ${finalRemoveResult.status}`} role="status" aria-live="polite">
                {finalRemoveResult.status === "completed" ? <CheckCircle2 size={18} aria-hidden="true" /> : <AlertTriangle size={18} aria-hidden="true" />}
                <div>
                  <strong>Last permanent delete: {finalRemoveResultStatusLabel(finalRemoveResult.status)}</strong>
                  <span>{finalRemoveResultMessage(finalRemoveResult)}</span>
                  {finalRemoveResult.volumes.map((volume) => <p key={volume.volumeId}>
                    <strong>{volume.label}</strong>{" · "}
                    {volume.observedDeltaBytes == null
                      ? "Free space changed by: not measured"
                      : `Free space changed by about ${volume.observedDeltaBytes < 0 ? "−" : "+"}${formatBytes(Math.abs(volume.observedDeltaBytes))} (other programs affect this too)`}
                    {" · "}{formatBytes(volume.archiveRetainedAllocatedBytes)} kept in safety archives (still uses space).
                  </p>)}
                </div>
              </div>
            ) : null}
          </div>
        </details>
      ) : null}
      {deletingBackup ? (
        <Suspense fallback={null}>
          <DeleteBackupDialog
            backup={deletingBackup}
            onClose={() => setDeletingBackup(null)}
            onDeleted={async (_summary, line) => {
              setStatusText(line);
              await refreshMutationActivity();
            }}
            onForgotten={async (line) => {
              setStatusText(line);
              await refreshMutationActivity();
            }}
          />
        </Suspense>
      ) : null}
    </section>
  );
}

/** "Delete didn't finish" or "Some copies stayed" for a backup whose delete started. */
export function backupDeleteStateLabel(backup: Pick<MutationActivityBackup, "deleteState">): string | null {
  switch (backup.deleteState) {
    case "deleting":
      return "Delete didn't finish · open Delete backup… again to finish it";
    case "partial":
      return "Some copies stayed after a delete · see Delete backup…";
    default:
      return null;
  }
}

function recoveryCapabilityNote(check: CapabilityCheckState): string {
  return check === "checking"
    ? "Checking whether this version of Code Hangar can change files…"
    : "Code Hangar couldn't check whether this version can change files, so restore and delete stay off.";
}

export function recoveryEmptyState(mutationAvailable: boolean, check: CapabilityCheckState = "ready") {
  if (check !== "ready") {
    return {
      title: check === "checking" ? "Checking what this version can do" : "Couldn't check what this version can do",
      detail: `${recoveryCapabilityNote(check)} Nothing is listed yet. Refresh reloads Recovery, but it doesn't check again what this version can do.`
    };
  }
  if (mutationAvailable) {
    return {
      title: "Nothing here yet",
      detail: "When you back up or move files with Review & clean, they show up here so you can restore them. Deleted files don't come here."
    };
  }
  return {
    title: "Recovery isn't part of this version",
    detail: "This version of Code Hangar doesn't include file actions, so it never moves files to a recovery folder or makes backups. Your files stay as they are."
  };
}

function finalCleanupCollapsedHint(
  summary: FinalRemovePreviewSummary | null,
  loading: boolean,
  executionUnknown: boolean,
  unavailableReason: string | null,
  expired: boolean
): string {
  if (executionUnknown) return "Checking how the last permanent delete ended. Don't start it again.";
  if (loading) return "Checking what can be deleted…";
  if (unavailableReason) return "Not available right now. Open to see why.";
  if (!summary) return "Nothing is deleted unless you open this and confirm.";
  if (expired) return "The check is more than 5 minutes old. Open it and press Check again.";
  return `${summary.ready + summary.needsArchiveV2} can be deleted · ${summary.blocked} must stay. Nothing is deleted unless you confirm.`;
}

export function formatRecoveryTimestamp(value?: string | null) {
  if (!value) return "Earlier";
  const timestamp = Date.parse(value);
  return Number.isNaN(timestamp) ? value : formatTimestamp(timestamp);
}

export interface FinalRemovePreviewSummary {
  ready: number;
  needsArchiveV2: number;
  blocked: number;
  blockedSubtrees: number;
}

export function summarizeFinalRemovePreview(preview: FinalRemoveBatchPreview): FinalRemovePreviewSummary {
  const eligibleTopologyIds = new Set(preview.eligibleTopologyGroupIds);
  const heldMemberCounts = new Map<string, { total: number; blocked: number }>();
  for (const object of preview.objects) {
    if (object.lifecycle !== "held") continue;
    const counts = heldMemberCounts.get(object.topologyGroupId) ?? { total: 0, blocked: 0 };
    counts.total += 1;
    if (object.eligibility !== "ready" && object.eligibility !== "needsArchiveV2") counts.blocked += 1;
    heldMemberCounts.set(object.topologyGroupId, counts);
  }
  const whollyEligibleTopologyIds = new Set(Array.from(eligibleTopologyIds).filter((topologyGroupId) => {
    const counts = heldMemberCounts.get(topologyGroupId);
    return Boolean(counts && counts.total > 0 && counts.blocked === 0);
  }));
  const selectedObjects = preview.objects.filter((object) => (
    object.lifecycle === "held"
    && (object.eligibility === "ready" || object.eligibility === "needsArchiveV2")
    && whollyEligibleTopologyIds.has(object.topologyGroupId)
  ));
  const heldObjects = preview.objects.filter((object) => object.lifecycle === "held");
  return {
    ready: selectedObjects.filter((object) => object.eligibility === "ready").length,
    needsArchiveV2: selectedObjects.filter((object) => object.eligibility === "needsArchiveV2").length,
    blocked: heldObjects.length - selectedObjects.length,
    blockedSubtrees: preview.projects.reduce((total, project) => total + project.blockedSubtrees.length, 0)
  };
}

export function finalRemoveProjectActionEnabled(
  project: FinalRemoveProjectPreview,
  mutationAvailable: boolean,
  mutationBusy: boolean,
  previewExpired = false
) {
  return mutationAvailable && !mutationBusy && !previewExpired && project.totalObjects > 0;
}

export function shouldShowFinalCleanup(
  heldEntryCount: number,
  preview: FinalRemoveBatchPreview | null,
  previewLoading: boolean,
  unavailableReason: string | null,
  forceVisible = false,
  mutationAvailable = false
): boolean {
  return forceVisible
    || heldEntryCount > 0
    || Boolean(preview?.projects.length)
    || previewLoading
    || Boolean(unavailableReason && (heldEntryCount > 0 || mutationAvailable));
}

export function finalRemoveVolumeQualityLabel(quality: FinalRemoveVolumeImpact["quality"]): string {
  return finalRemoveQualityLabel(quality);
}

export function finalRemoveResultMessage(result: FinalRemoveBatchResult): string {
  const unresolved = result.keptObjects + result.failedObjects;
  const deleted = `${finalRemoveItemCount(result.deletedObjects)} ${result.deletedObjects === 1 ? "was" : "were"} deleted`;
  if (result.status === "completed") {
    return `${deleted}; all safety archives were kept.`;
  }
  if (result.status === "cancelled") {
    return `You stopped the delete after ${deleted}. ${finalRemoveItemCount(unresolved)} ${unresolved === 1 ? "is" : "are"} still in the recovery folder; all safety archives were kept.`;
  }
  if (result.deletedObjects === 0 && result.failedObjects === 0) {
    return `Nothing was deleted; ${finalRemoveItemCount(unresolved)} ${unresolved === 1 ? "is" : "are"} still in the recovery folder. All safety archives were kept.`;
  }
  return `${deleted}; ${unresolved} ${unresolved === 1 ? "is" : "are"} still in the recovery folder or ${unresolved === 1 ? "needs" : "need"} a look. All safety archives were kept.`;
}

export interface RecoverySummary {
  /** Files in the recovery folder on THIS page. */
  heldFiles: number;
  /** Files in the recovery folder on every page (`restorableEntriesTotal`), from
   *  the same refresh as the page. Null when the backend didn't send it. */
  heldFilesTotal?: number | null;
  appListings: number;
  /** What can be restored: every page's files when the total is known, plus AI app lists. */
  restorableNow: number;
  storedRecords: number;
  /** Every recorded file on every page, any status (`storedEntriesTotal`). */
  storedRecordsTotal?: number | null;
  resolvedStoredRecords: number;
  verifiedBackups: number;
  totalBackups: number;
  diskActions: number;
  failedActions: number;
}

export function summarizeRecovery(activity: MutationActivityLog, appListingCount: number): RecoverySummary {
  const heldFiles = activity.storedEntries.filter((entry) => entry.status === "quarantined").length;
  const resolvedStoredRecords = activity.storedEntries.filter((entry) => entry.status !== "quarantined").length;
  const verifiedBackups = activity.backups.filter((backup) => backup.verified).length;
  const failedActions = activity.operations.filter((operation) => operation.status === "failed").length;
  // A total below what this page already shows can't be right; fall back to the page.
  const heldFilesTotal = typeof activity.restorableEntriesTotal === "number" && activity.restorableEntriesTotal >= heldFiles
    ? activity.restorableEntriesTotal
    : null;
  const storedRecordsTotal = typeof activity.storedEntriesTotal === "number" && activity.storedEntriesTotal >= activity.storedEntries.length
    ? activity.storedEntriesTotal
    : null;
  return {
    heldFiles,
    heldFilesTotal,
    appListings: appListingCount,
    restorableNow: (heldFilesTotal ?? heldFiles) + appListingCount,
    storedRecords: activity.storedEntries.length,
    storedRecordsTotal,
    resolvedStoredRecords,
    verifiedBackups: Math.max(verifiedBackups, activity.verifiedBackupsTotal ?? 0),
    totalBackups: Math.max(activity.backups.length, activity.backupsTotal ?? 0),
    diskActions: Math.max(activity.operations.length, activity.operationsTotal ?? 0),
    failedActions: Math.max(failedActions, activity.failedOperationsTotal ?? 0)
  };
}

export function recoveryHasRecords(activity: MutationActivityLog | null, appListingCount: number): boolean {
  return appListingCount > 0 || Boolean(
    activity && (
      activity.operations.length > 0 ||
      activity.storedEntries.length > 0 ||
      activity.backups.length > 0
    )
  );
}

/**
 * The line at the top of Recovery. Its count is every page's files
 * (`restorableEntriesTotal`), from the same refresh as the summary and the
 * Restore all buttons. Only when the backend sent no total does it fall back to
 * this page's count (Recovery lists 80 files a page) and say "on this page", so
 * a bare "80 can be restored" never sits next to a "Restore all 102 files".
 */
export function recoveryStatusBanner(summary: RecoverySummary, options: { pageShowsEveryFile?: boolean } = {}): string {
  const totalKnown = summary.heldFilesTotal != null;
  if (summary.restorableNow === 0) {
    return totalKnown
      ? "Nothing to restore. Below is what Code Hangar did before."
      : "Nothing to restore on this page. Below is what Code Hangar did before.";
  }
  const where = !totalKnown && options.pageShowsEveryFile === false && summary.heldFiles > 0 ? "On this page, " : "";
  const detail = recoveryRestorableSummaryDetail(summary);
  return `${where}${where ? detail.charAt(0).toLowerCase() + detail.slice(1) : detail} can be restored. Code Hangar never overwrites a file that's already there.`;
}

/** Files that can be restored: every page's when the backend sent the total, else this page's. */
export function recoveryHeldFilesCount(summary: RecoverySummary): number {
  return summary.heldFilesTotal ?? summary.heldFiles;
}

/**
 * The line under "Files in the recovery folder". With the total it counts every
 * page; without it, it says the count is this page's.
 */
export function recoveryFilesCardLine(summary: RecoverySummary | null): string {
  if (summary && summary.heldFilesTotal != null) {
    if (summary.heldFilesTotal > 0) {
      return summary.heldFiles === 0
        ? `${recoveryFileCount(summary.heldFilesTotal)} can be restored, all on other pages.`
        : `${recoveryFileCount(summary.heldFilesTotal)} can be restored.`;
    }
    return `Nothing to restore. ${recoveryFileCount(summary.resolvedStoredRecords)} here ${summary.resolvedStoredRecords === 1 ? "was" : "were"} already restored or deleted.`;
  }
  return summary && summary.heldFiles > 0
    ? `${recoveryFileCount(summary.heldFiles)} on this page can be restored.`
    : `Nothing on this page to restore. ${recoveryFileCount(summary?.resolvedStoredRecords ?? 0)} here ${summary?.resolvedStoredRecords === 1 ? "was" : "were"} already restored or deleted.`;
}

export function recoveryRestorableSummaryDetail(summary: RecoverySummary): string {
  const parts = [];
  const heldFiles = recoveryHeldFilesCount(summary);
  if (heldFiles > 0) {
    parts.push(recoveryFileCount(heldFiles));
  }
  if (summary.appListings > 0) {
    parts.push(`${summary.appListings} AI app project list${summary.appListings === 1 ? "" : "s"}`);
  }
  return parts.length > 0 ? parts.join(" + ") : "Nothing waiting";
}

export function recoveryPreviewItems<T>(items: readonly T[], expanded: boolean, limit = RECOVERY_PREVIEW_LIMIT): readonly T[] {
  return expanded ? items : items.slice(0, limit);
}

/**
 * The byte figure next to a past action. A move to a recovery folder shows what
 * it moved (`doneItemBytes`): `recoveredBytes` is space freed, and a move on the
 * same drive frees nothing, so it read "0 B". Deletes keep the space freed.
 */
export function recoveryOperationBytes(operation: MutationActivityOperation): number | null {
  if (operation.kind === "quarantine") {
    if (operation.doneItemBytes != null) return operation.doneItemBytes;
    // An older record without the moved size: a freed figure above 0 is still
    // what left the drive; a 0 says nothing about the move, so show none.
    return operation.recoveredBytes != null && operation.recoveredBytes > 0 ? operation.recoveredBytes : null;
  }
  return operation.recoveredBytes ?? null;
}

export function recoveryOperationMeta(operation: MutationActivityOperation): string {
  const parts = [];
  const bytes = recoveryOperationBytes(operation);
  if (bytes != null) {
    parts.push(formatBytes(bytes));
  }
  parts.push(formatRecoveryTimestamp(operation.finishedAt ?? operation.startedAt ?? operation.createdAt));
  return parts.join(" · ");
}

export function orderRecoveryStoredEntries(entries: readonly MutationStoredEntry[]): MutationStoredEntry[] {
  return [...entries].sort((left, right) => {
    const leftHeld = left.status === "quarantined" ? 0 : 1;
    const rightHeld = right.status === "quarantined" ? 0 : 1;
    return leftHeld - rightHeld || right.id - left.id;
  });
}

/** Label of the switch that shows files already restored or deleted (files still in the folder always show). */
export function storedEntryDisclosureLabel(total: number, held: number, expanded: boolean): string {
  if (expanded) return "Hide restored and deleted files";
  const done = Math.max(0, total - held);
  return `Show ${recoveryFileCount(done)} already restored or deleted`;
}

/**
 * The status line under a project's group heading. When the group has files on
 * other pages too, `countedHeld` (the same count as its Restore all button) leads,
 * so "80 can be restored" never sits next to "Restore all 1139 files".
 */
export function storedGroupStatusLabel(total: number, held: number, countedHeld?: number | null): string {
  const done = Math.max(0, total - held);
  if (held > 0 && countedHeld != null && countedHeld > held) {
    return `${countedHeld} can be restored · ${held} on this page`;
  }
  if (held > 0) {
    return done > 0
      ? `${held} can be restored · ${done} already restored or deleted`
      : `${held} can be restored`;
  }
  return `${recoveryFileCount(total)} already restored or deleted · nothing to restore`;
}

/**
 * Where a file's copy is, for its row. Only a file still in the recovery folder is "Now in" it;
 * a restored or deleted file's copy has left, so the old place is named in the past. For any
 * other state (for example a delete in progress) Code Hangar doesn't claim where the copy is,
 * and shows the raw path only in Detailed view.
 */
export function storedEntryLocationLabel(
  entry: Pick<MutationStoredEntry, "status" | "storedPath">,
  detailed = false
): string | null {
  const path = displayLocalPath(entry.storedPath);
  if (entry.status === "quarantined") return `Now in: ${path}`;
  if (LEFT_RECOVERY_FOLDER_STATUSES.has(entry.status)) return `Was in the recovery folder at ${path}`;
  return detailed ? `Recovery folder path: ${path}` : null;
}

/** Why the Restore buttons are off, for their hover help; null while they work. */
export function restoreDisabledReason(state: {
  mutationAvailable: boolean;
  mutationBusy: boolean;
  executionUnknown: boolean;
  check: CapabilityCheckState;
}): string | null {
  if (state.mutationAvailable && !state.mutationBusy) return null;
  if (state.executionUnknown) return RESTORE_PAUSED_HELP;
  if (state.check !== "ready") return "Restore stays off until Code Hangar can check what this version can do.";
  if (!state.mutationAvailable) return "This version of Code Hangar doesn't include file actions.";
  return "Wait for the current file action to finish.";
}

export function technicalActivityDisclosureLabel(total: number): string {
  const visible = Math.min(total, TECHNICAL_ACTIVITY_LIMIT);
  return total > TECHNICAL_ACTIVITY_LIMIT
    ? `Show technical details (${visible} of ${total})`
    : `Show technical details (${visible})`;
}

export function technicalActivityPathLabel(item: MutationActivityItem): string {
  const from = item.fromPath ? displayLocalPath(item.fromPath) : null;
  const to = item.toPath ? displayLocalPath(item.toPath) : null;
  if (from && to) return `${from} -> ${to}`;
  return from ?? to ?? "No path recorded";
}

export function restoreAllOutcomeLabel(outcome: RecoveryRestoreAllOutcome): string {
  switch (outcome) {
    case "restored": return "Restored";
    case "conflict": return "Not restored: a file was already in its place (nothing was overwritten)";
    case "notStarted": return "Not restored: the restore didn't start";
    case "unknown": return "Result unconfirmed. Refresh to check the file.";
    case "notTried": return "Not attempted during this restore";
  }
}

function recoveryFileCount(count: number): string {
  return `${count} file${count === 1 ? "" : "s"}`;
}

function backupNameTag(level: string): string {
  const tag = level ? `${level.charAt(0).toUpperCase()}${level.slice(1)}` : "None";
  return `Name tag: ${tag}`;
}

interface RecoveryEntryGroup {
  key: string;
  label: string;
  projectKnown: boolean;
  operationId: number | null;
  /** The project folder the group is named after (null when the project is unknown). */
  root: string | null;
  held: MutationStoredEntry[];
  done: MutationStoredEntry[];
  samplePath: string;
}

type RecoveryPreviewProject = Pick<FinalRemoveProjectPreview, "groupId" | "projectName" | "originalRoot">;

interface RecoveryGroupOwner {
  key: string;
  label: string;
  projectKnown: boolean;
  root: string | null;
}

/**
 * The rule that puts a file in a Recovery group: the deepest project in the list
 * that holds its original path, else the deepest removed project the permanent-delete
 * check knows, else the past action that moved it. Paths are normalized once, so
 * Restore all can apply the same rule to thousands of files.
 */
function recoveryGroupOwner(
  projects: readonly ProjectSummary[],
  previewProjects: readonly RecoveryPreviewProject[]
): (entry: Pick<MutationStoredEntry, "originalPath" | "operationId">) => RecoveryGroupOwner {
  const projectRoots = projects.map((project) => ({ project, root: normalizeLocalPath(project.path) }));
  const previewRoots = previewProjects
    .filter((project) => project.originalRoot)
    .map((project) => ({ project, root: normalizeLocalPath(project.originalRoot) }));
  return (entry) => {
    const path = normalizeLocalPath(entry.originalPath);
    // Exact component spelling is authoritative. NTFS directories can opt in
    // to case-sensitive names, so Foo and foo must remain separate projects.
    let project: ProjectSummary | null = null;
    for (const candidate of projectRoots) {
      if (pathIsInside(path, candidate.root) && (!project || candidate.project.path.length > project.path.length)) project = candidate.project;
    }
    if (project) return { key: `project:${project.id}`, label: project.name, projectKnown: true, root: project.path };
    // The renderer cannot prove native FileId. It may use a single folded
    // candidate for ordinary Windows presentation, but a same-depth tie is
    // ambiguous and stays outside every project group. The backend performs
    // the actual native-identity proof before returning Restore-all entries.
    const foldedPath = foldLocalPath(path);
    const aliasCandidates = projectRoots.filter((candidate) => pathIsInside(foldedPath, foldLocalPath(candidate.root)));
    const deepest = aliasCandidates.reduce((length, candidate) => Math.max(length, candidate.root.length), -1);
    const deepestCandidates = aliasCandidates.filter((candidate) => candidate.root.length === deepest);
    if (deepestCandidates.length === 1) {
      const candidate = deepestCandidates[0].project;
      return { key: `project:${candidate.id}`, label: candidate.name, projectKnown: true, root: candidate.path };
    }
    let previewProject: RecoveryPreviewProject | null = null;
    for (const candidate of previewRoots) {
      if (pathIsInside(path, candidate.root) && (!previewProject || candidate.project.originalRoot.length > previewProject.originalRoot.length)) previewProject = candidate.project;
    }
    if (previewProject) return { key: `removed:${previewProject.groupId}`, label: previewProject.projectName, projectKnown: true, root: previewProject.originalRoot };
    return { key: `operation:${entry.operationId ?? "unknown"}`, label: "A project not in your list", projectKnown: false, root: null };
  };
}

export function groupRecoveryEntries(
  entries: readonly MutationStoredEntry[],
  projects: readonly ProjectSummary[],
  previewProjects: readonly RecoveryPreviewProject[] = []
): RecoveryEntryGroup[] {
  const ownerOf = recoveryGroupOwner(projects, previewProjects);
  const groups = new Map<string, RecoveryEntryGroup>();
  for (const entry of orderRecoveryStoredEntries(entries)) {
    const owner = ownerOf(entry);
    const current = groups.get(owner.key) ?? {
      key: owner.key,
      label: owner.label,
      projectKnown: owner.projectKnown,
      operationId: entry.operationId ?? null,
      root: owner.root,
      held: [],
      done: [],
      samplePath: entry.originalPath
    };
    if (entry.status === "quarantined") current.held.push(entry);
    else current.done.push(entry);
    groups.set(owner.key, current);
  }
  return Array.from(groups.values()).sort((left, right) => (
    right.held.length - left.held.length || left.label.localeCompare(right.label)
  ));
}

/** The backend refuses longer exclusion lists; files a shorter list lets through are still filtered by `belongs`. */
const RESTORE_ALL_MAX_EXCLUDE_ROOTS = 10_000;

/**
 * What Restore all needs to cover a whole group, not only this page: the read-only
 * backend scope that lists the group's files on every page, and the same grouping
 * rule as this page, so a nested project's files stay in their own group.
 */
export function restoreAllScopeForGroup(
  group: Pick<RecoveryEntryGroup, "key" | "operationId" | "root">,
  projects: readonly ProjectSummary[],
  previewProjects: readonly RecoveryPreviewProject[] = []
): Pick<RecoveryRestoreAllGroup, "scope" | "belongs"> {
  const ownerOf = recoveryGroupOwner(projects, previewProjects);
  const belongs = (entry: Pick<MutationStoredEntry, "originalPath" | "operationId">) => ownerOf(entry).key === group.key;
  // Projects in the list always win over removed projects, so they are always other groups.
  const otherRoots = [
    ...projects.map((project) => project.path),
    ...(group.key.startsWith("project:") ? [] : previewProjects.map((project) => project.originalRoot))
  ].filter(Boolean);
  if (group.root) {
    const root = normalizeLocalPath(group.root);
    const nested = otherRoots.filter((other) => {
      const normalized = normalizeLocalPath(other);
      return normalized !== root && pathIsInside(normalized, root);
    });
    return {
      scope: { kind: "folder", root: group.root, excludeRoots: nested.slice(0, RESTORE_ALL_MAX_EXCLUDE_ROOTS) },
      belongs
    };
  }
  return {
    scope: { kind: "action", operationId: group.operationId, excludeRoots: otherRoots.slice(0, RESTORE_ALL_MAX_EXCLUDE_ROOTS) },
    belongs
  };
}

/** What Restore all covers for one group, with the key its counted total is kept under. */
type RestoreAllTarget = Pick<RecoveryRestoreAllGroup, "scope" | "belongs"> & { key: string };

/** Counted Restore all totals for one Recovery list (null: couldn't be counted). */
interface RestoreAllTotals {
  activity: MutationActivityLog | null;
  totals: ReadonlyMap<string, number | null>;
}

/** A count stays valid for the same group and the same backend scope. */
export function restoreAllTotalKey(groupKey: string, scope: RestorableEntriesScope) {
  return `${groupKey}\n${JSON.stringify(scope)}`;
}

/**
 * How many files Restore all would restore for a group, on every page: the same
 * read-only list and the same grouping rule Restore all uses. Null when the list
 * is cut short or fails, so the button never shows a number it can't stand behind.
 */
export async function countRestoreAllFiles(
  target: Pick<RecoveryRestoreAllGroup, "scope" | "belongs">,
  list: (scope: RestorableEntriesScope) => Promise<MutationRestorableEntries>
): Promise<number | null> {
  try {
    const listed = await list(target.scope);
    if (listed.truncated) return null;
    return listed.entries.filter((entry) => target.belongs(entry)).length;
  } catch {
    return null;
  }
}

/**
 * The Restore all button of one group. When this page shows every file, its
 * count is the total; otherwise the counted total from every page, once known
 * ("Restore all files" until then, or when it couldn't be counted).
 */
export function restoreAllButtonCopy({ heldOnPage, label, pageShowsEveryFile, countedTotal }: {
  heldOnPage: number;
  label: string;
  pageShowsEveryFile: boolean;
  countedTotal?: number | null;
}): { text: string; ariaLabel: string } {
  if (pageShowsEveryFile) {
    return { text: `Restore all ${heldOnPage} files`, ariaLabel: `Restore all ${heldOnPage} files from ${label}` };
  }
  // A count below what this page already shows is out of date; show no number.
  if (countedTotal == null || countedTotal < 1 || countedTotal < heldOnPage) {
    return { text: "Restore all files", ariaLabel: `Restore all files from ${label}, including those on other pages` };
  }
  if (countedTotal === 1) return { text: "Restore 1 file", ariaLabel: `Restore 1 file from ${label}` };
  const elsewhere = countedTotal - heldOnPage;
  return {
    text: `Restore all ${countedTotal} files`,
    ariaLabel: elsewhere > 0
      ? `Restore all ${countedTotal} files from ${label}, including ${elsewhere} on other pages`
      : `Restore all ${countedTotal} files from ${label}`
  };
}

function parentFolder(path: string) {
  const trimmed = path.replace(/[\\/]+$/, "");
  const cut = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  return cut > 0 ? trimmed.slice(0, cut) : trimmed;
}

function pathIsInside(normalizedPath: string, normalizedRoot: string) {
  const rootPrefix = normalizedRoot.endsWith("\\") ? normalizedRoot : `${normalizedRoot}\\`;
  return normalizedPath === normalizedRoot || normalizedPath.startsWith(rootPrefix);
}

function normalizeLocalPath(path: string) {
  let normalized = path
    .replace(/^\\\\\?\\UNC\\/i, "\\\\")
    .replace(/^\\\\\?\\/i, "")
    .replace(/\//g, "\\");
  if (/^[a-zA-Z]:/.test(normalized)) normalized = `${normalized[0].toUpperCase()}${normalized.slice(1)}`;
  if (normalized.length > 3) normalized = normalized.replace(/\\+$/, "");
  return normalized;
}

/** Presentation-only candidate key. Never send this as path authority. */
function foldLocalPath(path: string) {
  return normalizeLocalPath(path).toLocaleLowerCase("en-US");
}

function recoveryOperationKindLabel(kind: string) {
  switch (kind) {
    case "quarantine":
      return "Moved to a recovery folder";
    case "restore":
      return "Restored";
    case "backup":
      return "Backup";
    case "purge":
    case "final_remove":
    case "permanent_delete":
    case "permanent_delete_batch":
      return "Deleted permanently";
    case "delete_after_backup":
      return "Delete after backup";
    case "recycle":
      return "Sent to the Recycle Bin";
    case "delete_no_backup":
      return "Delete permanently, no backup";
    case "backup_delete":
      return "Deleted a backup";
    case "backup_forget":
      return "Forgot a backup";
    default:
      return humanizeIdentifier(kind);
  }
}

const REVIEW_DELETE_OPERATION_KINDS: ReadonlySet<string> = new Set<ReviewDeleteOperationKind>([
  "delete_after_backup",
  "delete_no_backup",
  "recycle"
]);

/** True for the journal kinds of Review & clean's three delete modes. */
export function isReviewDeleteOperationKind(kind: string): kind is ReviewDeleteOperationKind {
  return REVIEW_DELETE_OPERATION_KINDS.has(kind);
}

/** "Payments API" when the reviewed folder is a listed project, otherwise the folder itself. */
function reviewDeleteTargetLabel(targetRoot: string, projects: readonly Pick<ProjectSummary, "name" | "path">[]) {
  // This lookup chooses a display label only; the reviewed delete authority is
  // bound separately in the backend. Ordinary Windows aliases should keep the
  // friendly project name here without reintroducing a folded path decision.
  const root = foldLocalPath(targetRoot).replace(/\\+$/, "");
  const project = projects.find((candidate) => foldLocalPath(candidate.path).replace(/\\+$/, "") === root);
  return project ? project.name : displayLocalPath(targetRoot);
}

function countLabel(count: number, one: string, many = `${one}s`) {
  return `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;
}

// A delete past a link hold (AI Connector only). The Local edition never
// records one, and its bundle leaves these words out.
const linkHoldPassWords = import.meta.env.MODE === "connector" || import.meta.env.MODE === "test" ? connectorLinkHoldPassWords : null;

/**
 * The Past actions line of a Review & clean delete or Recycle Bin send:
 * "Delete after backup · Payments API · 1,240 files · backup in D:\Backups\Payments API",
 * "Sent to the Recycle Bin · Payments API · 12 items",
 * "Delete permanently, no backup · Payments API · 1,240 files".
 * The count is what this action deleted or sent, never the reviewed total, so an
 * action that didn't finish says "deleted" or "sent" after its number. It never
 * says the files were undone or put back.
 */
export function reviewDeleteOperationTitle(
  operation: Pick<MutationActivityOperation, "kind" | "status" | "reviewDelete">,
  projects: readonly Pick<ProjectSummary, "name" | "path">[] = []
): string {
  const title = recoveryOperationTitle(operation);
  const detail = operation.reviewDelete;
  if (!detail) return title;
  const finished = operation.status === "done" || operation.status === "completed";
  const parts = [title, reviewDeleteTargetLabel(detail.targetRoot, projects)];
  if (detail.mode === "recycleBin") {
    const count = detail.recycleItems != null ? countLabel(detail.recycleItems, "item") : countLabel(detail.doneFiles, "file");
    parts.push(finished ? count : `${count} sent`);
  } else {
    const count = countLabel(detail.doneFiles, "file");
    parts.push(finished ? count : `${count} deleted`);
  }
  if (detail.mode === "backupThenDelete" && detail.backup) {
    parts.push(detail.backup.deleted ? "backup deleted since" : `backup in ${displayLocalPath(detail.backup.folder)}`);
  }
  const pass = detail.linkHoldPass ? linkHoldPassWords?.(detail.linkHoldPass) : null;
  if (pass) parts.push(pass);
  return parts.join(" · ");
}

/** What the Past actions row shows about one Recycle Bin send's items. */
export type RecycleChipState =
  | { state: "ready"; counts: RecycleStatusCount[] }
  | { state: "failed" };

const RECYCLE_CHIP_ORDER: readonly RecycleItemStatus[] = ["inRecycleBin", "restoredOutside", "gone", "unknown"];

const RECYCLE_CHIP_LABELS: Record<RecycleItemStatus, { alone: string; counted: (count: number) => string }> = {
  inRecycleBin: { alone: "In the Recycle Bin", counted: (count) => `${count.toLocaleString("en-US")} in the Recycle Bin` },
  restoredOutside: { alone: "Restored outside Code Hangar", counted: (count) => `${count.toLocaleString("en-US")} restored outside Code Hangar` },
  gone: { alone: "No longer in the Recycle Bin", counted: (count) => `${count.toLocaleString("en-US")} no longer in the Recycle Bin` },
  // A lookup that failed is never shown as gone or as still there.
  unknown: { alone: "Can't check where they are right now", counted: (count) => `${count.toLocaleString("en-US")} can't be checked right now` }
};

/**
 * The chips of one Recycle Bin send. When every item is in the same place the
 * chip is just that place ("In the Recycle Bin"); otherwise each place gets its
 * count ("10 in the Recycle Bin", "2 restored outside Code Hangar").
 */
export function recycleStatusChipLabels(counts: readonly RecycleStatusCount[]): string[] {
  const totals = new Map<RecycleItemStatus, number>();
  for (const row of counts) {
    if (!RECYCLE_CHIP_LABELS[row.status] || !Number.isFinite(row.count) || row.count <= 0) continue;
    totals.set(row.status, (totals.get(row.status) ?? 0) + row.count);
  }
  const present = RECYCLE_CHIP_ORDER.filter((status) => totals.has(status));
  if (present.length === 1) return [RECYCLE_CHIP_LABELS[present[0]].alone];
  return present.map((status) => RECYCLE_CHIP_LABELS[status].counted(totals.get(status) ?? 0));
}

/** A Recycle Bin send whose items are worth looking for: it ended, and it sent something. */
function recycleSendIsChecked(operation: Pick<MutationActivityOperation, "kind" | "status" | "reviewDelete">) {
  return operation.kind === "recycle"
    && operation.status !== "executing"
    && operation.reviewDelete?.recycleItems !== 0
    && operation.reviewDelete?.doneFiles !== 0;
}

/** The ids of the Recycle Bin sends on screen whose chips are checked, in list order. */
export function recycleSendsToCheck(operations: readonly Pick<MutationActivityOperation, "id" | "kind" | "status" | "reviewDelete">[]): number[] {
  return operations.filter(recycleSendIsChecked).map((operation) => operation.id);
}

/** One read-only status check; a refusal becomes "couldn't check", never a guess. */
export async function readRecycleChipState(
  operationId: number,
  load: (operationId: number) => Promise<RecycleStatusCount[]>
): Promise<RecycleChipState> {
  try {
    return { state: "ready", counts: await load(operationId) };
  } catch {
    return { state: "failed" };
  }
}

/**
 * Opening a backup folder or the Recycle Bin changes nothing. A refusal (for
 * example in the browser preview) goes to the status bar in plain words.
 */
export async function openFromRecovery(
  open: () => void | Promise<void>,
  action: string,
  report: (text: string) => void
): Promise<void> {
  try {
    await open();
  } catch (error) {
    report(backendErrorLine(error, action, { unchanged: "Nothing changed." }));
  }
}

/** The chips line of one Recycle Bin send, with "Checking…" until the first check answers. */
export function recycleChipsView(state: RecycleChipState | undefined) {
  if (!state) return <small>Checking where these items are now…</small>;
  if (state.state === "failed") {
    return <small>Code Hangar couldn&apos;t check the Recycle Bin just now. Press Refresh to check again.</small>;
  }
  const labels = recycleStatusChipLabels(state.counts);
  if (labels.length === 0) return null;
  return (
    <span className="signal-chip-list recovery-recycle-chips" aria-label="Where these items are now">
      {labels.map((label) => <span className="signal-chip" key={label}>{label}</span>)}
    </span>
  );
}

/**
 * The Past actions title. A finished action keeps its past-tense name; one that
 * failed is never titled as if it happened ("Moved to a recovery folder" for a
 * move that moved nothing), so it reads as the attempt plus "didn't finish".
 */
export function recoveryOperationTitle(operation: { kind: string; status: string }) {
  if (operation.status !== "failed") return recoveryOperationKindLabel(operation.kind);
  switch (operation.kind) {
    case "quarantine":
      return "Move to a recovery folder · didn't finish";
    case "restore":
      return "Restore · didn't finish";
    case "backup":
      return "Backup · didn't finish";
    case "purge":
    case "final_remove":
    case "permanent_delete":
    case "permanent_delete_batch":
      return "Permanent delete · didn't finish";
    case "delete_after_backup":
      return "Delete after backup · didn't finish";
    case "recycle":
      return "Send to the Recycle Bin · didn't finish";
    case "delete_no_backup":
      return "Delete permanently, no backup · didn't finish";
    default:
      return `${humanizeIdentifier(operation.kind)} · didn't finish`;
  }
}

export function recoveryStatusLabel(status: string) {
  switch (status) {
    case "completed":
    case "done":
      return "Done";
    case "running":
    case "in_progress":
    case "executing":
      return "In progress";
    case "failed":
      return "Failed";
    case "pending":
      return "Waiting";
    case "cancelled":
    case "stopped":
      return "Stopped";
    // A delete or Recycle Bin send that Code Hangar was stopped in the middle of,
    // then checked at the next start. It is never resumed or undone.
    case "interrupted_settled":
      return "Interrupted, then checked";
    default:
      return humanizeIdentifier(status);
  }
}

export function recoveryStoredEntryStatusLabel(status: string) {
  switch (status) {
    case "quarantined":
      return "In the recovery folder";
    case "restored":
      return "Restored";
    case "restore_content_mismatch":
      return "The restored file doesn't match the saved copy; check it yourself";
    case "purged":
    case "final_removed":
    case "permanently_deleted":
      return "Deleted permanently; safety archive kept";
    default:
      return recoveryStatusLabel(status);
  }
}

function formatRemovedAt(removedAtUnix: number) {
  if (!removedAtUnix) return "earlier";
  try {
    return new Date(removedAtUnix * 1000).toLocaleString();
  } catch {
    return "earlier";
  }
}

function humanizeIdentifier(value: string) {
  return value
    .split(/[_-]+/g)
    .filter(Boolean)
    .map((part) => `${part.charAt(0).toUpperCase()}${part.slice(1)}`)
    .join(" ") || "Unknown";
}
