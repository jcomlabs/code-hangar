import { AlertTriangle, CheckCircle2, CircleStop, Loader2, X } from "lucide-react";
import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";

import {
  afterBackupLines,
  afterStoppedCheck,
  backUpForDelete,
  CHECK_EXPIRED_LINE,
  checksAfterModeSwitch,
  checksWithout,
  chooseBackupFolder,
  confirmAndDelete,
  deleteButtonLabel,
  deleteCheckBlockedReason,
  deleteDialogTitle,
  deleteSummaryLine,
  freesLine,
  keepFilesNote,
  keptExamples,
  keptLine,
  keptLinks,
  keptReasonLabel,
  keptTotal,
  msUntilCheckExpires,
  recheckChangeLine,
  recycleCardState,
  sameDriveWarning,
  watchedDeps,
  whenCheckExpires,
  type ReviewDeleteDeps,
  type ReviewDeleteResultContext
} from "../reviewDeleteFlow";
import { backendErrorParagraph } from "../backendMessage";
import { unlistedFoldersLine } from "../cleanupScopeReasons";
import { heldLinkWhere, linkHoldPassedLine, linkHoldExplanation, stayingLinksLine, stayingLinksNotListed } from "../deleteLinks";
import type { BackupFolderCheck, DeleteCheck, DeleteLinkHoldPlace, DeleteSummary, LinkHoldApprovalCapability, MutationProgress, OperationPlan, ReviewDeleteMode, UnlistedInclude } from "../types";
import { includesUnlisted } from "../reviewDeleteFlow";
import {
  BACKUP_LISTING_NOTE,
  BACKUP_LISTING_STOP_HELP,
  BACKUP_LISTING_STOPPING_NOTE,
  backupListingTitle,
  CACHES_HELP,
  CACHES_LABEL,
  cachesWarning,
  CHECK_PROGRESS_NOTE,
  CHECK_STOP_HELP,
  CHECK_STOPPED,
  CHECK_STOPPING_NOTE,
  checkProgressPercent,
  checkProgressTitle,
  GIT_HELP,
  GIT_LABEL,
  gitWarning,
  includeFirstReason,
  isCheckProgress,
  isStoppedCheck,
  keptWholeLine,
  listedLine,
  neverLine,
  NO_UNLISTED,
  REBUILDABLE_HELP,
  REBUILDABLE_LABEL,
  rebuildableLine,
  tickedUnlistedBytes,
  UNLISTED_TITLE,
  unlistedGroups,
  unreadableLine,
  KEPT_FILES_TITLE,
  PRIVATE_HELP,
  PRIVATE_LABEL,
  privateWarning,
  PROTECTED_HELP,
  PROTECTED_LABEL,
  protectedWarning
} from "../unlistedWords";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import { Term } from "../Term";
import { TERM_HELP } from "../termHelp";
import { DialogCloseContext } from "./dialogCloseContext";
import { MutationProgressPanel } from "./MutationProgress";
import "./delete-files.css";

export interface DeleteFilesTarget {
  /** "Payments API", a folder name or a file name. */
  name: string;
  kind: "project" | "folder" | "file";
  /** The full path shown in the summary line. */
  path: string;
}

type Step =
  | { kind: "choose" }
  | { kind: "sameDrive"; destination: string; folder: BackupFolderCheck }
  | { kind: "backingUp"; destination: string }
  /** The backup is done; the check that binds it runs (it only reads). */
  | { kind: "checkingAfterBackup"; destination: string }
  | { kind: "afterBackup"; backupId: number; folder: string }
  | { kind: "deleting"; from: "choose" | "afterBackup" };

type Checks = Partial<Record<ReviewDeleteMode, DeleteCheck>>;

interface PendingLinkHoldApproval {
  capability: LinkHoldApprovalCapability;
  context: string;
  uiGeneration: number;
}

/** The UI-side context retained with a capability. The backend independently
 * binds and verifies the complete live file/link digest; this key makes an old
 * React callback fail before IPC after any visible mode, target, backup or tick change. */
function linkHoldApprovalContext(
  plan: OperationPlan,
  mode: ReviewDeleteMode,
  backupId: number | null,
  unlisted: UnlistedInclude
): string {
  return JSON.stringify([
    plan.target.nodeId,
    plan.target.path,
    plan.targetFingerprint,
    mode,
    backupId,
    unlisted.rebuildable,
    unlisted.git,
    unlisted.caches,
    Boolean(unlisted.private),
    Boolean(unlisted.protected)
  ]);
}

const TICK_AGAIN_LINE = "Code Hangar checked the files again. Tick the box again to delete them.";

/** An optional slot renders only when the host passed something visible. */
function slotHasContent(node: ReactNode): boolean {
  return node !== null && node !== undefined && typeof node !== "boolean" && node !== "";
}

/** A new way to delete starts without passing a link hold: its passed checks go. */
function withoutPassedHolds(checks: Checks): Checks {
  const kept: Checks = {};
  for (const [mode, check] of Object.entries(checks) as [ReviewDeleteMode, DeleteCheck][]) {
    if (!check.linkHold?.passed) kept[mode] = check;
  }
  return kept;
}

/** Shown instead of the other two ways in a folder outside the projects (owner decision, 20 Nov 2026). */
export const BACKUP_ONLY_LINE = "This folder isn't in your projects, so Code Hangar deletes here only after a backup, which keeps a copy in Recovery. To delete another way, open it in File Explorer and delete it there.";

const MODE_COPY: Record<ReviewDeleteMode, { title: string; badge?: string; body: string; help: string }> = {
  backupThenDelete: {
    title: "Back up, then delete",
    badge: "Recommended",
    body: "Code Hangar copies the files to a folder you choose and checks every copy, then deletes them from the project. The backup stays, so you can copy files back from it. To get a file back you copy it from the backup folder yourself: Code Hangar doesn't put it back for you.",
    help: "Two steps: Code Hangar copies the files to a folder you choose and checks every copy, then deletes them. One Windows question covers both. The backup stays until you delete it in Recovery, and private files stay in the project."
  },
  recycleBin: {
    title: "Send to the Recycle Bin",
    body: "No backup folder needed. You can restore them from the Windows Recycle Bin until it's emptied.",
    help: "Sends the files to the Windows Recycle Bin. You can restore them from there until it's emptied, and their space is freed only then."
  },
  noBackup: {
    title: "Delete permanently, no backup",
    body: "Deletes the files for good. Code Hangar keeps no copy, and they can't be restored.",
    help: "Deletes the files for good: Code Hangar keeps no copy, and they don't go to the Recycle Bin. You confirm with a tick and the exact number of files."
  }
};

/**
 * A check that lists ticked folders kept as one item can take minutes (owner
 * decision of 26 Sep): where it is, and Stop. The same look as a backup's
 * progress. `countsOnly`: the check before Back up, then delete makes its
 * backup counts the files without reading them. `beforeBackup`: Back up, then
 * delete lists them the same way before it copies anything.
 */
export function UnlistedCheckProgress({
  progress,
  countsOnly,
  stopping,
  onStop,
  beforeBackup = false
}: {
  progress: MutationProgress;
  countsOnly: boolean;
  stopping: boolean;
  onStop: () => void;
  beforeBackup?: boolean;
}) {
  const shown = stopping ? { ...progress, cancelling: true } : progress;
  const heading = beforeBackup ? backupListingTitle(shown) : checkProgressTitle(shown, countsOnly);
  const percent = checkProgressPercent(shown);
  const current = shown.phase !== "listing" ? shown.current : "";
  const note = beforeBackup
    ? shown.cancelling ? BACKUP_LISTING_STOPPING_NOTE : BACKUP_LISTING_NOTE
    : shown.cancelling ? CHECK_STOPPING_NOTE : CHECK_PROGRESS_NOTE;
  return (
    <div className="mutation-progress delete-files-check-progress" role="status" aria-live="polite">
      <div className="mutation-progress-head">
        <Loader2 className="mutation-progress-spin" size={15} aria-hidden="true" />
        <strong>{heading}</strong>
        <button
          type="button"
          className="secondary-button compact mutation-progress-stop"
          disabled={shown.cancelling}
          data-help={beforeBackup ? BACKUP_LISTING_STOP_HELP : CHECK_STOP_HELP}
          onClick={onStop}
        >
          <CircleStop size={13} /> {shown.cancelling ? "Stopping…" : "Stop"}
        </button>
      </div>
      {percent !== null ? (
        <div className="mutation-progress-track" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent} aria-label={heading}>
          <div className="mutation-progress-fill" style={{ width: `${percent}%` }} />
        </div>
      ) : null}
      {current ? <p className="mutation-progress-current" title={current}>{current}</p> : null}
      <p className="mutation-progress-note">{note}</p>
    </div>
  );
}

/**
 * Review & clean › Delete (final plan §6, Screens 2 to 6). The flow itself is
 * in reviewDeleteFlow.ts; this dialog only shows each step and asks. It holds
 * the backup it makes for Back up, then delete, so that backup never becomes
 * the page's backup for moving.
 */
export function DeleteFilesDialog({
  plan,
  target,
  deps: givenDeps,
  progress,
  onStop,
  onClose,
  onFinished,
  onBusyChange,
  initialMode = "backupThenDelete",
  initialChecks,
  secondOpinion,
  backupOnly = false,
  onShowInFileExplorer,
  now = Date.now
}: {
  plan: OperationPlan;
  target: DeleteFilesTarget;
  deps: ReviewDeleteDeps;
  /** Live progress while the backup or the delete runs; null otherwise. */
  progress: MutationProgress | null;
  /** Stop the running backup or delete (mutation_cancel_current). */
  onStop: () => void;
  /** Closed without deleting. `note` says what stays, for example after Keep the files. */
  onClose: (note: string | null) => void;
  /** The delete ran; the host shows the result card and closes the dialog. */
  onFinished: (summary: DeleteSummary, context: ReviewDeleteResultContext) => void;
  /** True while a backup or a delete runs, so the host keeps other file actions off. */
  onBusyChange?: (busy: boolean, mode: ReviewDeleteMode) => void;
  initialMode?: ReviewDeleteMode;
  /** Checks the host already ran for this plan (each is used as is, never re-run until it expires). */
  initialChecks?: Partial<Record<ReviewDeleteMode, DeleteCheck>>;
  /**
   * Optional advice shown under the ways to delete (AI Connector only; the
   * Local edition never passes it). It only advises: the mode, the tick and
   * every button never depend on it. A function gets the way to delete picked now, so a
   * new way is a new ask.
   */
  secondOpinion?: ReactNode | ((mode: ReviewDeleteMode, links: DeleteLinkHoldPlace) => ReactNode);
  /** A folder outside the projects (a temporary look): only Back up, then delete is offered. */
  backupOnly?: boolean;
  /** Opens the target in File Explorer, where the person can delete it themselves. */
  onShowInFileExplorer?: () => void;
  now?: () => number;
}) {
  const [mode, setMode] = useState<ReviewDeleteMode>(backupOnly ? "backupThenDelete" : initialMode);
  // The way to delete when the backup or delete starts, for the host's Stop words.
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const [checks, setChecks] = useState<Checks>(() => ({ ...initialChecks }));
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [acknowledged, setAcknowledged] = useState(false);
  const [step, setStep] = useState<Step>({ kind: "choose" });
  const [afterBackupCheck, setAfterBackupCheck] = useState<DeleteCheck | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [expired, setExpired] = useState(false);
  const [showKept, setShowKept] = useState(false);
  // The person requested a local check past the link hold after reviewing its warning
  // (AI Connector only). The host still requires a default-No native Windows Yes before the
  // backend records approval. Optional model advice neither sets nor clears this state.
  const [pastLinkHold, setPastLinkHold] = useState(false);
  // Backend-issued one-shot capability for opening the next native question. The ref is cleared
  // before the IPC await. A UI generation plus the visible context rejects retained callbacks
  // before IPC; the backend independently spends it before Windows asks and verifies the complete
  // current-context digest again only after native Yes.
  const pendingLinkHoldApproval = useRef<PendingLinkHoldApproval | null>(null);
  const linkHoldUiGeneration = useRef(0);
  const shownLinkHoldApproval = useRef<string | null>(null);
  const invalidateLinkHoldCapability = useCallback(() => {
    pendingLinkHoldApproval.current = null;
    shownLinkHoldApproval.current = null;
    linkHoldUiGeneration.current += 1;
  }, []);
  // Folders the scan keeps as one item that the person ticked. Each off by default.
  const [unlisted, setUnlisted] = useState<UnlistedInclude>(NO_UNLISTED);
  // What the dialog showed with nothing ticked: Stop while listing comes back to it.
  const untickedChecks = useRef<Checks>({ ...initialChecks });
  const request = useRef(0);
  // A backup or a delete: the host keeps other file actions off and shows their progress.
  const fileActionRunning = step.kind === "backingUp" || step.kind === "deleting";
  const running = fileActionRunning || step.kind === "checkingAfterBackup";
  const runningRef = useRef(running);
  runningRef.current = running;
  const closeIfIdle = useCallback(() => {
    if (runningRef.current) return false;
    onClose(null);
    return true;
  }, [onClose]);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(closeIfIdle);
  const radioName = useId();

  useEffect(() => {
    onBusyChange?.(fileActionRunning, modeRef.current);
  }, [fileActionRunning, onBusyChange]);

  // A check with ticked folders lists them now and can take minutes (owner
  // decision of 26 Sep): while one runs, its progress shows here with Stop.
  // Every check goes through `deps.check`, so the first check, the one after
  // the backup and the one after 5 minutes all show it.
  const [listingChecks, setListingChecks] = useState(0);
  const listingRef = useRef(0);
  const countsOnlyRef = useRef(false);
  // Why the backend refused to pass the link hold on the last check, so a check that ran
  // out can say that instead of "more than 5 minutes old".
  const linkHoldRefusal = useRef<string | null>(null);
  const [checkProgress, setCheckProgress] = useState<MutationProgress | null>(null);
  const [stoppingCheck, setStoppingCheck] = useState(false);
  const deps = useMemo<ReviewDeleteDeps>(() => watchedDeps(givenDeps, {
    listing: (started, countsOnly) => {
      if (started) {
        countsOnlyRef.current = countsOnly;
        // A new run starts with Stop not pressed.
        setStoppingCheck(false);
      }
      listingRef.current += started ? 1 : -1;
      setListingChecks((count) => count + (started ? 1 : -1));
    },
    // Once the backup is done and every copy checked, the check that binds it
    // runs: it only reads, so the host stops treating a file action as running.
    backedUp: () => setStep((current) => current.kind === "backingUp" ? { kind: "checkingAfterBackup", destination: current.destination } : current)
  }), [givenDeps]);
  const listing = listingChecks > 0;
  useEffect(() => {
    if (!listing) {
      setCheckProgress(null);
      setStoppingCheck(false);
      return;
    }
    const read = givenDeps.checkProgress;
    if (!read) return;
    let active = true;
    const poll = async () => {
      try {
        const snapshot = await read();
        if (active) setCheckProgress(isCheckProgress(snapshot) ? snapshot : null);
      } catch {
        // A poll that fails says nothing about the check, which answers for itself.
      }
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 400);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [listing, givenDeps]);
  const stopCheck = useCallback(() => {
    setStoppingCheck(true);
    void givenDeps.stopCheck?.().catch(() => undefined);
  }, [givenDeps]);
  // Closing the dialog stops a check that is still listing: nobody would see its list.
  const stopOnClose = useRef(givenDeps.stopCheck);
  stopOnClose.current = givenDeps.stopCheck;
  useEffect(() => () => {
    if (listingRef.current > 0) void stopOnClose.current?.().catch(() => undefined);
  }, []);
  // Shown only once the backend reports the check: Stop before that would be lost.
  const checkLive = listing && checkProgress ? checkProgress : null;

  const runCheck = useCallback(async (forMode: ReviewDeleteMode, backupId: number | null = null, stopped: "untick" | "keep" = "untick") => {
    const id = ++request.current;
    const pending = pendingLinkHoldApproval.current;
    // Consume the UI copy before any await, including a busy/error result.
    pendingLinkHoldApproval.current = null;
    shownLinkHoldApproval.current = null;
    const context = linkHoldApprovalContext(plan, forMode, backupId, unlisted);
    const localApproval = pending
      && pending.uiGeneration === linkHoldUiGeneration.current
      && pending.context === context
      ? pending.capability
      : undefined;
    if (pending && !localApproval) setPastLinkHold(false);
    setChecking(true);
    setCheckError(null);
    try {
      const check = localApproval
        ? includesUnlisted(unlisted)
          ? await deps.check(plan, forMode, backupId, pastLinkHold, unlisted, localApproval)
          : await deps.check(plan, forMode, backupId, pastLinkHold, undefined, localApproval)
        : includesUnlisted(unlisted)
          ? await deps.check(plan, forMode, backupId, pastLinkHold, unlisted)
          : pastLinkHold ? await deps.check(plan, forMode, backupId, true) : await deps.check(plan, forMode, backupId);
      if (id !== request.current) return null;
      // Stopped while listing the ticked folders: back to how the dialog was with nothing ticked.
      if (isStoppedCheck(check) && stopped === "untick") {
        const back = afterStoppedCheck(untickedChecks.current, check);
        setUnlisted(back.unlisted);
        setPastLinkHold(back.pastLinkHold);
        setChecks(back.checks);
        setAcknowledged(back.acknowledged);
        setExpired(back.expired);
        setNote(back.note);
        return null;
      }
      // The backend refused to pass the link hold: say why, and check the list as usual.
      if (pastLinkHold && check.blocker?.code.startsWith("linkHold")) {
        setPastLinkHold(false);
        linkHoldRefusal.current = check.blocker.message;
        setNote(check.blocker.message);
        return null;
      }
      setChecks((current) => ({ ...current, [forMode]: check }));
      return check;
    } catch (error) {
      if (id === request.current) {
        if (localApproval) {
          invalidateLinkHoldCapability();
          setPastLinkHold(false);
          // No in Windows is a choice, not a failure: say so and check the list as it was.
          if (/cancelled in Windows/i.test(String(error))) {
            setNote("You chose No in Windows, so the link stays and nothing was approved or deleted.");
            return null;
          }
        }
        setCheckError(backendErrorParagraph(error, "check the files", { unchanged: "Nothing was deleted." }));
      }
      return null;
    } finally {
      if (id === request.current) setChecking(false);
    }
  }, [deps, invalidateLinkHoldCapability, plan, pastLinkHold, unlisted]);

  // Each mode reviews its own list: the first time it's picked, check it.
  useEffect(() => {
    if (step.kind !== "choose" || checks[mode] || checkError) return;
    void runCheck(mode);
  }, [mode, checks, checkError, step.kind, runCheck]);

  // The check any card can use for its drive facts and counts.
  const baseCheck = checks[mode] ?? checks.backupThenDelete ?? checks.recycleBin ?? checks.noBackup ?? null;
  const recycleCard = recycleCardState(baseCheck);
  const [recycleSettingsError, setRecycleSettingsError] = useState<string | null>(null);
  const openRecycleBinSettings = useCallback(async () => {
    setRecycleSettingsError(null);
    try {
      await deps.openRecycleBinSettings?.();
    } catch (error) {
      setRecycleSettingsError(String(error));
    }
  }, [deps]);

  // Recycle Bin hidden in this build: never leave it selected.
  useEffect(() => {
    if (mode === "recycleBin" && baseCheck && recycleCard.hidden) setMode("backupThenDelete");
  }, [mode, baseCheck, recycleCard.hidden]);

  // The check whose previewId the next confirm would use.
  const activeCheck: DeleteCheck | null = step.kind === "afterBackup"
    ? afterBackupCheck
    : mode === "backupThenDelete" ? null : checks[mode] ?? null;
  // The check whose time limit the dialog watches: the reviewable one, or, before a backup,
  // the counts-only list checked past a link hold (its local approval runs out too).
  const expiryCheck: DeleteCheck | null = activeCheck
    ?? (mode === "backupThenDelete" && step.kind === "choose" ? checks.backupThenDelete ?? null : null);

  // A tick confirms one reviewed list: any new list (a re-check, even with
  // the same count) needs a new tick.
  const activePreviewId = activeCheck?.previewId ?? null;
  useEffect(() => {
    setAcknowledged(false);
  }, [activePreviewId]);

  const recheck = useCallback(async () => {
    const previous = expiryCheck;
    if (!previous) return;
    invalidateLinkHoldCapability();
    const backupId = step.kind === "afterBackup" ? step.backupId : null;
    // A Stop here keeps the ticks: the list is simply not valid until checked again.
    const fresh = await runCheck(previous.mode, backupId, "keep");
    if (!fresh) {
      // The backend refused to pass the link hold (the local approval ran out or was used):
      // its own words say so; otherwise the list is simply old.
      const refusal = linkHoldRefusal.current;
      linkHoldRefusal.current = null;
      setExpired(true);
      setNote(refusal ?? CHECK_EXPIRED_LINE);
      return;
    }
    if (fresh.blocker) {
      setExpired(true);
      setNote(fresh.blocker.message);
      return;
    }
    // A list a link holds, and "Back up, then delete" before its backup, have no previewId by
    // design: they are current, not old. Only a reviewable list without one has run out.
    const heldAgain = Boolean(fresh.linkHold && !fresh.linkHold.passed);
    const countsOnly = heldAgain || (previous.mode === "backupThenDelete" && step.kind === "choose");
    if (!fresh.previewId && !countsOnly) {
      setExpired(true);
      setNote(CHECK_EXPIRED_LINE);
      return;
    }
    if (step.kind === "afterBackup") setAfterBackupCheck(fresh);
    setExpired(false);
    if (heldAgain) {
      // The link warning shows again with its own choice. After a backup that choice is gone
      // with the approval that ran out, so say what remains.
      setAcknowledged(false);
      setNote(step.kind === "afterBackup"
        ? "The local approval ran out before the delete. The backup stays. Keep the files, then start again from the project when you want to."
        : null);
      return;
    }
    // A stopped check had no count, so there is nothing to compare with.
    const changed = isStoppedCheck(previous) ? null : recheckChangeLine(previous, fresh);
    if (changed) {
      setAcknowledged(false);
      setNote(changed);
    } else if (acknowledged) {
      // Same count, but a new list: the tick is cleared with it.
      setNote(TICK_AGAIN_LINE);
    }
  }, [expiryCheck, acknowledged, invalidateLinkHoldCapability, runCheck, step]);

  // After 5 minutes the reviewed list is no longer valid. A plain list is checked again by
  // itself; a list with ticked folders only turns old, with Check again: checking it again
  // reads every file in those folders, so it never runs while nobody asked for it.
  const checkExpired = useCallback(() => {
    if (whenCheckExpires(unlisted) === "markExpired") {
      setExpired(true);
      setNote(CHECK_EXPIRED_LINE);
      return;
    }
    void recheck();
  }, [recheck, unlisted]);
  useEffect(() => {
    if (running || expired) return;
    const wait = msUntilCheckExpires(expiryCheck, now());
    if (wait === null) return;
    const timer = window.setTimeout(checkExpired, wait);
    return () => window.clearTimeout(timer);
  }, [expiryCheck, checkExpired, expired, now, running]);

  const pickMode = (next: ReviewDeleteMode) => {
    // While ticked folders are listed, Stop first: a new way would wait for that check.
    if (running || listing || next === mode) return;
    invalidateLinkHoldCapability();
    setMode(next);
    // Passing a link hold is asked for one way to delete at a time.
    setPastLinkHold(false);
    setChecks((current) => withoutPassedHolds(checksAfterModeSwitch(current)));
    setAcknowledged(false);
    setNote(null);
    setExpired(false);
    setCheckError(null);
  };

  const runBackup = async (destination: string, allowSameVolume: boolean) => {
    invalidateLinkHoldCapability();
    setNote(null);
    setStoppingCheck(false);
    setStep({ kind: "backingUp", destination });
    const outcome = await backUpForDelete(deps, plan, destination, allowSameVolume, pastLinkHold, unlisted);
    if (outcome.kind !== "backedUp") {
      setStep({ kind: "choose" });
      setNote(outcome.message);
      return;
    }
    setAfterBackupCheck(outcome.check);
    setChecks((current) => ({ ...current, backupThenDelete: outcome.check }));
    const afterBackupStep: Step = { kind: "afterBackup", backupId: outcome.backupId, folder: outcome.folder };
    setStep(afterBackupStep);
    // Stopped while the backup's files were checked: the backup stays, and Check again offers the delete.
    if (isStoppedCheck(outcome.check)) {
      setExpired(true);
      setNote(`${CHECK_STOPPED} Your backup stays in ${outcome.folder}.`);
      return;
    }
    // The one Windows question before the backup covered the delete too: go straight on.
    // If the files changed since, Windows asks about the delete again; past a link hold
    // the delete keeps its own click.
    if (!pastLinkHold && deleteCheckBlockedReason(outcome.check, false) === null && msUntilCheckExpires(outcome.check, now()) !== 0) {
      await runDelete(outcome.check, afterBackupStep);
    }
  };

  const chooseFolder = async () => {
    setNote(null);
    // Ticked private and protected files are copied too, so the space they need counts.
    const keptKindsBytes = unlisted.private || unlisted.protected ? plan.mutationScope?.protectedFileBytes ?? 0 : 0;
    const choice = await chooseBackupFolder(deps, plan, tickedUnlistedBytes(checks.backupThenDelete ?? null) + keptKindsBytes);
    if (choice.kind === "cancelled") return;
    if (choice.kind === "refused" || choice.kind === "failed") {
      setStep({ kind: "choose" });
      setNote(choice.message);
      return;
    }
    if (choice.kind === "askSameDrive") {
      setStep({ kind: "sameDrive", destination: choice.destination, folder: choice.folder });
      return;
    }
    await runBackup(choice.destination, choice.allowSameVolume);
  };

  const runDelete = async (check: DeleteCheck, fromStep: Step = step) => {
    if (msUntilCheckExpires(check, now()) === 0) {
      checkExpired();
      return;
    }
    const previousStep = fromStep;
    const from = previousStep.kind === "afterBackup" ? "afterBackup" : "choose";
    const folder = previousStep.kind === "afterBackup" ? previousStep.folder : null;
    setNote(null);
    setStep({ kind: "deleting", from });
    const outcome = await confirmAndDelete(deps, check, acknowledged);
    if (outcome.kind === "done") {
      onFinished(outcome.summary, {
        targetName: target.name,
        reviewedFiles: check.ready.files,
        reviewedItems: check.ready.items,
        backupFolder: folder,
        // A temporary look isn't in the list, so its emptied folder is just a folder.
        targetKind: backupOnly && target.kind === "project" ? "folder" : target.kind
      });
      return;
    }
    if (outcome.requiresNewBackup && previousStep.kind === "afterBackup") {
      // The backend explicitly refused before deleting: the consumed check and
      // its backup cannot authorize another click. Return to a fresh check and
      // a new backup, while leaving the earlier backup folder in place.
      setAfterBackupCheck(null);
      setChecks({});
      setStep({ kind: "choose" });
      setAcknowledged(false);
      setExpired(false);
      setCheckError(null);
      setNote(`${outcome.message} The earlier backup folder remains at ${previousStep.folder}, but it cannot be used for this delete. Code Hangar is checking the files again; then choose a folder and back up again.`);
      return;
    }
    // A refused delete deletes nothing: go back to where the person was.
    setStep(previousStep.kind === "afterBackup" ? previousStep : { kind: "choose" });
    setAcknowledged(false);
    // The backend no longer holds this list: never offer it again. After a
    // backup the note offers Check again; otherwise the way is re-checked.
    if (outcome.reviewGone) {
      if (previousStep.kind === "afterBackup") setExpired(true);
      else setChecks((current) => checksWithout(current, check.mode));
    } else if (/Press Check again/.test(outcome.message)) {
      // The refusal asks for a new check (links or projects changed since): offer the button
      // right next to the sentence that asks for it.
      setExpired(true);
    }
    setNote(outcome.message);
  };

  const title = deleteDialogTitle(target);
  const shownCheck = step.kind === "afterBackup" ? afterBackupCheck : baseCheck;
  const blocker = shownCheck?.blocker ?? null;
  const kept = shownCheck?.kept ?? [];
  const keptSummary = keptLine(kept);
  const examples = keptExamples(kept);
  const linksLine = shownCheck ? stayingLinksLine(shownCheck) : null;
  const stayingLinks = shownCheck?.stayingLinks ?? [];
  const linksNotListed = shownCheck ? stayingLinksNotListed(shownCheck) : 0;
  const modeCheck = checks[mode] ?? null;
  const linkHold = shownCheck?.linkHold ?? null;
  const holdExplanation = blocker ? null : linkHoldExplanation(linkHold);
  // node_modules and the like: kept as one item unless ticked below.
  const groups = unlistedGroups(plan, shownCheck);
  // Files the check keeps because they are private or protected: each kind has its own tick.
  const privateKept = shownCheck?.kept.find((group) => group.reason === "private" && group.count > 0) ?? null;
  const protectedKept = shownCheck?.kept.find((group) => group.reason === "protected" && group.count > 0) ?? null;
  const unlistedLine = groups.length > 0 ? null : unlistedFoldersLine(plan.mutationScope);
  const unlistedFolders = groups.flatMap((group) => group.folders);
  const listedSummary = listedLine(unlistedFolders);
  const unreadableSummary = unreadableLine(unlistedFolders);
  const keptWholeSummary = keptWholeLine(unlistedFolders);
  // Only when nothing else explains an empty list (no link hold, nothing kept).
  const includeFirst = !linkHold && keptTotal(kept) === 0 ? includeFirstReason(groups, unlisted) : null;
  const tick = (next: UnlistedInclude) => {
    if (running || checking) return;
    invalidateLinkHoldCapability();
    // What the dialog shows with nothing ticked: Stop while listing comes back to it.
    if (!includesUnlisted(unlisted)) untickedChecks.current = checks;
    setUnlisted(next);
    // A new list: every way to delete checks it again, and a link hold is asked about again.
    setPastLinkHold(false);
    setChecks({});
    setAcknowledged(false);
    setNote(null);
    setExpired(false);
    setCheckError(null);
  };
  const refusedForSize = blocker?.code === "unlistedTooBig";
  // A stopped check isn't a refusal: the note says so, and the choices stay.
  const stoppedCheck = isStoppedCheck(shownCheck);
  const keepChoices = refusedForSize || stoppedCheck;
  const capability = linkHold?.passed ? null : linkHold?.approvalCapability ?? null;
  const capabilityContext = capability ? linkHoldApprovalContext(plan, mode, null, unlisted) : null;
  const capabilityCallback = capability && capabilityContext
    ? `${capabilityContext}:${capability.generation}:${capability.challenge}`
    : null;
  shownLinkHoldApproval.current = capabilityCallback;
  const deletePastLink = () => {
    if (running || checking) return;
    if (!capability || !capabilityContext || shownLinkHoldApproval.current !== capabilityCallback) return;
    const uiGeneration = linkHoldUiGeneration.current + 1;
    linkHoldUiGeneration.current = uiGeneration;
    pendingLinkHoldApproval.current = { capability, context: capabilityContext, uiGeneration };
    // A second click or a callback retained by another render cannot reuse it.
    shownLinkHoldApproval.current = null;
    setPastLinkHold(true);
    setChecks((current) => checksWithout(current, mode));
    setAcknowledged(false);
    setNote(null);
    // An earlier list may have turned old; the one checked past the link is new.
    setExpired(false);
    setCheckError(null);
  };
  // Every link that stays (the ones holding the list and any other), so the advice says "links"
  // when there is more than one. Links only: the files a link points to stay too, but aren't links.
  const linksKept = keptLinks(kept);
  const slotContent = typeof secondOpinion === "function"
    ? secondOpinion(mode, includesUnlisted(unlisted) ? { linkHold, deletePastLink, linksKept, unlisted } : { linkHold, deletePastLink, linksKept })
    : secondOpinion;
  // A link holding the list is the reason the button can't be pressed, in the warning's own words.
  const blockedReason = holdExplanation && !checking
    ? holdExplanation.title
    : mode === "backupThenDelete" && step.kind === "choose"
    ? blocker?.message ?? (checking || !modeCheck ? "Code Hangar is still checking the files." : modeCheck.ready.files === 0 ? includeFirst ?? "Nothing here can be deleted: every item stays in the project." : null)
    : step.kind === "choose" && mode === "recycleBin" && recycleCard.disabledReason
      ? recycleCard.disabledReason
      : activeCheck && !activeCheck.blocker && activeCheck.ready.files === 0 && includeFirst
        ? includeFirst
        : deleteCheckBlockedReason(activeCheck, acknowledged);
  const primaryDisabled = running || checking || expired || blockedReason !== null;
  const primaryHelp = blockedReason
    ?? (expired ? CHECK_EXPIRED_LINE : null)
    ?? (mode === "backupThenDelete" && step.kind === "choose"
      ? "Opens the folder picker. Then one Windows question covers the backup and the delete. The delete runs only after every copy is checked; if a file changes meanwhile, nothing is deleted until you look again and press Delete."
      : mode === "recycleBin"
        ? "Sends exactly these files to the Recycle Bin. Files that changed since the check stay in the project."
        : "Deletes exactly these files for good. Files that changed since the check stay in the project.");
  // A stopped check has no count to show.
  const labelCheck = step.kind === "afterBackup" ? afterBackupCheck : activeCheck ?? modeCheck;
  // A held list has no count worth showing ("Delete 0 files" would read as a promise).
  const primaryLabel = deleteButtonLabel(mode, isStoppedCheck(labelCheck) || holdExplanation ? null : labelCheck, step.kind === "afterBackup");
  const pressPrimary = () => {
    if (primaryDisabled) return;
    if (step.kind === "afterBackup") {
      if (afterBackupCheck) void runDelete(afterBackupCheck);
      return;
    }
    if (mode === "backupThenDelete") {
      void chooseFolder();
      return;
    }
    if (activeCheck) void runDelete(activeCheck);
  };
  const afterBackup = step.kind === "afterBackup" && afterBackupCheck && !stoppedCheck ? afterBackupLines(afterBackupCheck, step.folder) : null;

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={() => { if (!running) onClose(null); }}>
      <div
        ref={dialogRef}
        className="command-dialog reset-all-dialog delete-files-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="delete-files-title"
        aria-describedby="delete-files-summary"
        aria-busy={running || checking}
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onDialogKeyDown}
      >
        <header className="dialog-header">
          <div>
            <strong id="delete-files-title">{title}</strong>
            <span id="delete-files-summary">
              {shownCheck && !blocker ? deleteSummaryLine(shownCheck, target.path) : target.path}
            </span>
          </div>
          {!running ? (
            <button className="icon-button" type="button" onClick={() => onClose(null)} aria-label="Cancel" data-help="Close without deleting anything.">
              <X size={16} />
            </button>
          ) : null}
        </header>
        <div className="reset-all-body delete-files-body">
          {!shownCheck && !checkError && !checkLive ? (
            <p className="delete-files-checking" role="status">Checking the files… Code Hangar reads each file once to make sure it deletes only what you reviewed.</p>
          ) : null}
          {checkLive ? (
            <UnlistedCheckProgress progress={checkLive} countsOnly={countsOnlyRef.current} stopping={stoppingCheck} onStop={stopCheck} />
          ) : null}
          {checkError ? (
            <div className="reset-all-warning" role="alert">
              <AlertTriangle size={18} />
              <span>{checkError}</span>
              <button type="button" className="secondary-button slim" data-help="Checks the files again. Checking deletes nothing." onClick={() => {
                setCheckError(null);
                // Clearing the error alone only hid it when a list was still cached.
                if (step.kind === "afterBackup") void recheck();
                else setChecks((current) => checksWithout(current, mode));
              }}>Check again</button>
            </div>
          ) : null}
          {blocker && !stoppedCheck ? (
            <p className="reset-all-warning delete-files-blocker" role="alert">
              <AlertTriangle size={18} />
              <span>{blocker.message}</span>
            </p>
          ) : null}

          {!blocker && keptSummary ? (
            <div className="delete-files-kept">
              <p>
                {keptSummary}{" "}
                <button type="button" className="inline-link" aria-expanded={showKept} data-help="Lists up to 8 of the files that stay, with the reason for each." onClick={() => setShowKept((open) => !open)}>
                  See which
                </button>
              </p>
              {showKept ? (
                <ul className="delete-files-kept-list">
                  {examples.rows.map((row, index) => <li key={`${row.name}-${index}`}><strong>{row.name}</strong> · {row.reason}</li>)}
                  {examples.more > 0 ? <li className="muted">…and {examples.more.toLocaleString()} more</li> : null}
                </ul>
              ) : null}
              {shownCheck && !shownCheck.folderWouldEmpty && keptTotal(kept) > 0 && target.kind !== "file" ? (
                <p className="muted">Because of them, the {target.kind === "project" ? "project folder" : "folder"} stays.</p>
              ) : null}
            </div>
          ) : null}

          {!blocker && shownCheck && unlistedLine ? <p className="delete-files-note">{unlistedLine}</p> : null}

          {groups.length > 0 && (!blocker || keepChoices) && (shownCheck || keepChoices) ? (
            <fieldset className="delete-files-unlisted" disabled={running || checking || step.kind !== "choose"}>
              <legend><Term help={TERM_HELP.keptAsOneItem}>{UNLISTED_TITLE}</Term></legend>
              {groups.map((group) => group.kind === "rebuildable" ? (
                <div key={group.kind} className="delete-files-unlisted-group">
                  <p>{rebuildableLine(group.folders)}</p>
                  <label className="confirm-action-acknowledge" data-help={REBUILDABLE_HELP}>
                    <input type="checkbox" checked={unlisted.rebuildable} onChange={(event) => tick({ ...unlisted, rebuildable: event.target.checked })} />
                    <span>{REBUILDABLE_LABEL}</span>
                  </label>
                </div>
              ) : group.kind === "caches" ? (
                // Product contract: the shared caches other
                // programs use are deletable, behind this one tick, with the
                // list it covers and the warning on screen.
                <div key={group.kind} className="delete-files-unlisted-group delete-files-caches">
                  <p><AlertTriangle size={16} aria-hidden="true" /> {cachesWarning(group.folders)}</p>
                  <label className="confirm-action-acknowledge" data-help={CACHES_HELP}>
                    <input type="checkbox" checked={unlisted.caches} onChange={(event) => tick({ ...unlisted, caches: event.target.checked })} />
                    <span>{CACHES_LABEL}</span>
                  </label>
                </div>
              ) : group.kind === "git" ? (
                <div key={group.kind} className="delete-files-unlisted-group delete-files-danger" role="note">
                  <p><AlertTriangle size={16} aria-hidden="true" /> {gitWarning(group.folders)}</p>
                  <label className="confirm-action-acknowledge" data-help={GIT_HELP}>
                    <input type="checkbox" checked={unlisted.git} onChange={(event) => tick({ ...unlisted, git: event.target.checked })} />
                    <span>{GIT_LABEL}</span>
                  </label>
                </div>
              ) : (
                <p key={group.kind} className="muted">{neverLine(group.folders)}</p>
              ))}
              {!blocker && listedSummary ? <p className="delete-files-small" role="status">{listedSummary}</p> : null}
              {!blocker && unreadableSummary ? <p className="delete-files-small">{unreadableSummary}</p> : null}
              {!blocker && keptWholeSummary ? <p className="delete-files-small">{keptWholeSummary}</p> : null}
            </fieldset>
          ) : null}

          {(privateKept || protectedKept || unlisted.private || unlisted.protected) && (!blocker || keepChoices) ? (
            // Product contract: a project can be cleaned completely. Its own private and
            // protected files have their own ticks, each with what it holds on screen.
            <fieldset className="delete-files-unlisted delete-files-kept-kinds" disabled={running || checking || step.kind !== "choose"}>
              <legend>{KEPT_FILES_TITLE}</legend>
              {privateKept || unlisted.private ? (
                <div className="delete-files-unlisted-group delete-files-danger" role="note">
                  {privateKept ? <p><AlertTriangle size={16} aria-hidden="true" /> {privateWarning(privateKept.count, privateKept.examples)}</p> : null}
                  <label className="confirm-action-acknowledge" data-help={PRIVATE_HELP}>
                    <input type="checkbox" checked={Boolean(unlisted.private)} onChange={(event) => tick({ ...unlisted, private: event.target.checked })} />
                    <span>{PRIVATE_LABEL}</span>
                  </label>
                </div>
              ) : null}
              {protectedKept || unlisted.protected ? (
                <div className="delete-files-unlisted-group delete-files-danger" role="note">
                  {protectedKept ? <p><AlertTriangle size={16} aria-hidden="true" /> {protectedWarning(protectedKept.count, protectedKept.examples)}</p> : null}
                  <label className="confirm-action-acknowledge" data-help={PROTECTED_HELP}>
                    <input type="checkbox" checked={Boolean(unlisted.protected)} onChange={(event) => tick({ ...unlisted, protected: event.target.checked })} />
                    <span>{PROTECTED_LABEL}</span>
                  </label>
                </div>
              ) : null}
            </fieldset>
          ) : null}

          {!blocker && linksLine ? (
            <div className="delete-files-links">
              <p>{linksLine}</p>
              <ul className="delete-files-links-list" aria-label="Links that stay">
                {stayingLinks.map((link) => (
                  <li key={link.path}>
                    <code>{link.path}</code>
                    {link.kind !== "link" ? <span className="muted"> · {keptReasonLabel(link.kind)}</span> : null}
                  </li>
                ))}
                {linksNotListed > 0 ? <li className="muted">…and {linksNotListed.toLocaleString()} more</li> : null}
              </ul>
            </div>
          ) : null}

          {holdExplanation && linkHold ? (
            <div className="delete-files-links delete-files-link-hold" role="note">
              <p><strong>{holdExplanation.title}</strong></p>
              <p>{holdExplanation.body}</p>
              <ul className="delete-files-links-list" aria-label="Links that keep every file">
                {linkHold.links.map((link) => (
                  <li key={link.path}><code>{link.path}</code> {heldLinkWhere(link)}</li>
                ))}
                {linkHold.linksTotal > linkHold.links.length ? <li className="muted">…and {(linkHold.linksTotal - linkHold.links.length).toLocaleString()} more</li> : null}
              </ul>
            </div>
          ) : null}
          {!blocker && linkHold?.passed ? <p className="delete-files-note" role="status">{linkHoldPassedLine(linkHold.linksTotal)}</p> : null}

          {step.kind === "choose" || (step.kind === "deleting" && step.from === "choose") ? (
            <fieldset className="delete-files-modes" disabled={running || listing}>
              <legend>How do you want to delete them?</legend>
              {(["backupThenDelete", "recycleBin", "noBackup"] as const).map((option) => {
                if (option === "recycleBin" && recycleCard.hidden) return null;
                if (backupOnly && option !== "backupThenDelete") return null;
                const copy = MODE_COPY[option];
                const disabledReason = option === "recycleBin" ? recycleCard.disabledReason : null;
                const optionFrees = option === "recycleBin" ? null : freesLine(checks[option] ?? baseCheck);
                return (
                  <label key={option} className={`toggle-row delete-files-mode${mode === option ? " selected" : ""}`} data-help={disabledReason ?? copy.help}>
                    <input type="radio" name={radioName} value={option} checked={mode === option} onChange={() => pickMode(option)} />
                    <span>
                      <strong>{copy.title}{copy.badge ? <em className="delete-files-badge"> · {copy.badge}</em> : null}</strong>
                      <small>{copy.body}</small>
                      {option === "backupThenDelete" && optionFrees ? <small className="delete-files-small">{optionFrees} if the backup is on another drive.</small> : null}
                      {option === "noBackup" && optionFrees ? <small className="delete-files-small">{optionFrees}.</small> : null}
                      {option === "recycleBin" ? <small className="delete-files-small">The space is freed only when the Recycle Bin is emptied.</small> : null}
                      {option === "recycleBin" ? recycleCard.lines.map((line) => <small key={line} className="delete-files-small">{line}</small>) : null}
                      {disabledReason ? <small className="delete-files-refusal">{disabledReason}</small> : null}
                      {option === "recycleBin" && recycleCard.settingsMissing ? (
                        <span className="inline-actions delete-files-recycle-fix">
                          <button type="button" className="secondary-button compact" onClick={(event) => { event.preventDefault(); void openRecycleBinSettings(); }} data-help="Opens the Recycle Bin's Properties in Windows. Press OK there, then Check again. Opening it changes nothing by itself.">Open Recycle Bin settings</button>
                          <button type="button" className="secondary-button compact" disabled={checking} onClick={(event) => { event.preventDefault(); void runCheck("recycleBin"); }} data-help="Checks again whether these files fit in the Recycle Bin.">Check again</button>
                        </span>
                      ) : null}
                      {recycleSettingsError && option === "recycleBin" ? <small className="delete-files-refusal" role="alert">{recycleSettingsError}</small> : null}
                    </span>
                  </label>
                );
              })}
              {backupOnly ? (
                <p className="delete-files-note" role="note">
                  {BACKUP_ONLY_LINE}
                  {onShowInFileExplorer ? (
                    <>
                      {" "}
                      <button type="button" className="secondary-button compact" onClick={(event) => { event.preventDefault(); onShowInFileExplorer(); }} data-help="Opens this place in File Explorer. Opening it changes nothing; anything you delete there is up to you and Windows.">Show in File Explorer</button>
                    </>
                  ) : null}
                </p>
              ) : null}
            </fieldset>
          ) : null}

          {!running && step.kind === "choose" && slotHasContent(slotContent) ? (
            <div className="delete-files-slot"><DialogCloseContext.Provider value={closeIfIdle}>{slotContent}</DialogCloseContext.Provider></div>
          ) : null}

          {step.kind === "sameDrive" ? (
            <p className="reset-all-warning" role="alert">
              <AlertTriangle size={18} />
              <span>{sameDriveWarning(step.folder.drive)}</span>
            </p>
          ) : null}

          {afterBackup ? (
            <div className="delete-files-after-backup" role="status">
              <p><CheckCircle2 size={16} aria-hidden="true" /> <strong>{afterBackup.title}</strong></p>
              <p>{afterBackup.body}</p>
              {afterBackup.changed ? <p className="muted">{afterBackup.changed}</p> : null}
            </div>
          ) : null}

          {running ? (
            // The check after the backup shows its own progress above, when it lists ticked folders.
            fileActionRunning && progress && !isCheckProgress(progress) ? (
              <MutationProgressPanel progress={progress} onCancel={onStop} deleteMode={mode} />
            ) : checkLive ? null : step.kind === "backingUp" && isCheckProgress(progress) ? (
              // Back up, then delete lists the ticked folders before it copies anything.
              <UnlistedCheckProgress progress={progress} countsOnly={false} stopping={stoppingCheck} onStop={stopCheck} beforeBackup />
            ) : (
              <p className="delete-files-checking" role="status">
                {step.kind === "backingUp" ? "Step 1 of 2 · Starting the backup…" : step.kind === "checkingAfterBackup" ? "Backup done: every copy checked. Checking the files…" : "Starting…"}
              </p>
            )
          ) : null}

          {note ? (
            <p className="delete-files-note" role="status" aria-live="polite">
              {note}
              {expired ? (
                <>
                  {" "}
                  <button type="button" className="inline-link" data-help="Checks the files again. Checking deletes nothing." onClick={() => { setExpired(false); setNote(null); void recheck(); }}>Check again</button>
                </>
              ) : null}
            </p>
          ) : null}

          {!running && step.kind === "choose" && expiryCheck?.expiresAt && !expired ? (
            <p className="muted delete-files-valid">Valid for 5 minutes.</p>
          ) : null}

          {!running && step.kind === "choose" && mode === "backupThenDelete" ? (
            <p className="muted">Next you choose the backup folder, and one Windows question covers the backup and the delete. After every copy is checked, the files are deleted.</p>
          ) : null}
          {!running && step.kind === "choose" && mode === "recycleBin" ? (
            <p className="muted">You can restore them from the Recycle Bin until it's emptied. Code Hangar keeps no copy.</p>
          ) : null}
          {step.kind === "choose" && mode === "noBackup" && activeCheck && !activeCheck.blocker ? (
            <div className="delete-files-danger">
              <p>
                These {activeCheck.ready.files.toLocaleString()} file{activeCheck.ready.files === 1 ? "" : "s"} will be deleted for good. Code Hangar keeps no copy, they won't be in the Recycle Bin, and they can't be restored.
              </p>
              <label className="confirm-action-acknowledge" data-help="Required for a delete with no backup. Changing the way to delete clears this tick.">
                <input type="checkbox" checked={acknowledged} disabled={running} onChange={(event) => setAcknowledged(event.target.checked)} />
                <span>I understand these files can't be recovered</span>
              </label>
            </div>
          ) : null}
        </div>
        <div className="reset-all-actions">
          {step.kind === "sameDrive" ? (
            <>
              <button type="button" className="secondary-button" data-help="Opens the folder picker again. Nothing is copied yet." onClick={() => { setStep({ kind: "choose" }); void chooseFolder(); }}>
                Choose another folder…
              </button>
              <button type="button" className="primary-button" data-help="Backs up to this folder on the project's own drive. One Windows question covers the backup and the delete; the files are deleted only after every copy is checked." onClick={() => void runBackup(step.destination, true)}>
                Back up there anyway
              </button>
            </>
          ) : step.kind === "afterBackup" ? (
            <>
              <button type="button" className="secondary-button" data-dialog-initial-focus data-help="Deletes nothing. Your backup stays in the folder you chose." onClick={() => onClose(keepFilesNote(step.folder))}>
                Keep the files
              </button>
              <button type="button" className="danger-button" disabled={primaryDisabled} data-help={primaryHelp} onClick={pressPrimary}>
                {primaryLabel}
              </button>
            </>
          ) : (
            <>
              {!running ? (
                <button type="button" className="secondary-button" data-dialog-initial-focus data-help="Close this dialog. Nothing is deleted." onClick={() => onClose(null)}>
                  Cancel
                </button>
              ) : null}
              <button
                type="button"
                className="danger-button"
                disabled={primaryDisabled}
                data-help={primaryHelp}
                onClick={pressPrimary}
              >
                {primaryLabel}
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

export default DeleteFilesDialog;
