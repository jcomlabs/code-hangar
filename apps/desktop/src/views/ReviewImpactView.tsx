import { useEffect, useRef, useState, type Dispatch, type RefObject, type SetStateAction } from "react";
import { AlertTriangle, CheckCircle2, ListChecks, ShieldCheck } from "lucide-react";
import { api } from "../api";
import { ConceptHelp } from "../BeginnerHelp";
import { Term } from "../Term";
import { TERM_HELP } from "../termHelp";
import { mutationMoveCompletionMessage, mutationMoveOutcome } from "../interactionFeedback";
import { deletableUnlistedCount, nothingToDeleteReason, unlistedFoldersLine } from "../cleanupScopeReasons";
import { retainedBreakdown, retainedItemsPhrase } from "../cleanupScopeWords";
import { reviewDeleteOutcome, type ReviewDeleteResultContext } from "../reviewDeleteFlow";
import { removalResultNeedsFinish } from "../removalChoiceWords";
import {
  projectRemovalAppNames,
  type PendingProjectRemoval,
  type ProjectRemovalResult,
  type RemovalStepState
} from "../removeProjectDialog";
import { DecisionAssessmentCard } from "./DecisionAssessmentCard";
import { MutationProgressPanel } from "./MutationProgress";
import "./delete-files.css";
import type {
  DanglingAfter,
  DeleteSummary,
  FilePreview,
  MutationMoveSummary,
  MutationProgress,
  OperationPlan,
  PlanPreviewStatus,
  ProjectSummary,
  RiskReport, OrphanedFile } from "../types";
import { CountUp, PlanList, alreadyBrokenAllMissing, alreadyBrokenCountLabel, alreadyBrokenNote, alreadyBrokenTitle, dependentSentence, formatBytes, formatDependentRow, formatOptionalBytes, isAlreadyBrokenLink, revealResult, type PlanRow } from "../ui";

/** Scrolls a delete or move result into view when a new one appears, not when the page reopens with an old one. */
function useRevealNewResult(result: unknown, ref: RefObject<HTMLElement | null>) {
  const seen = useRef(result);
  useEffect(() => {
    if (result && result !== seen.current) revealResult(ref.current);
    seen.current = result;
  }, [result, ref]);
}

type PlanTarget = { nodeId: number; label: string; kind: string };
type DiscoverView = "projects" | "search" | "lost" | "assets" | "duplicates";
type SafeManageResultView = "summary" | "attention" | "details";
type FreeSpaceStep = "backup" | "move" | "delete";

/**
 * Whether Delete…, Back up… and Move to recovery folder… can be pressed, and
 * why not. Each button asks for its own one-use permission when pressed (owner
 * decision of 2026-09-24), so there is no separate unlock state here. A move
 * still needs a backup made for this exact check; Delete… never does (it
 * makes its own backup, or none, inside the Delete dialog).
 */
export function safeManageActionState({
  planReady,
  backupId,
  busy,
  linksComplete = true,
  planStale = false,
  partialScan = false,
  recoveryPending = false,
  deletableFiles = null,
  nothingToDelete = "Nothing here can be deleted: every item stays in the project.",
  deleteOffered = false
}: {
  planReady: boolean;
  backupId: number | null;
  busy: boolean;
  /** False while the link check is still running; backup and move wait for it. */
  linksComplete?: boolean;
  /** True when files changed since the check. */
  planStale?: boolean;
  /** True when some folders weren't fully scanned; Delete… waits for a full scan. */
  partialScan?: boolean;
  /** An earlier file action didn't finish; nothing can be deleted until it's settled. */
  recoveryPending?: boolean;
  /** Files the check could delete (private and shared files excluded), when known. */
  deletableFiles?: number | null;
  /** The true reason when deletableFiles is 0 (nothingToDeleteReason of the check's counts). */
  nothingToDelete?: string;
  /** True when this build offers Delete… here. */
  deleteOffered?: boolean;
}) {
  const backupReady = backupId !== null;
  const blockedReason = busy
    ? "Wait for the current backup or move to finish."
    : !planReady
      ? "Run the cleanup check first."
      : !linksComplete
        ? "Wait for the link check to finish, then press Check again."
        : planStale
          ? "Files changed since the check. Press Check again first."
          : null;
  const deleteBlockedReason = busy
    ? "Wait for the current action to finish."
    : !planReady
      ? "Run the cleanup check first."
      : !linksComplete
        ? "Wait for the link check to finish."
        : partialScan
          ? "Some folders weren't fully scanned. Re-scan the project, then press Check again."
          : planStale
            ? "Files changed since the check. Press Check again first."
            : recoveryPending
              ? "An earlier action didn't finish. Decide what to do first."
              : deletableFiles === 0
                ? nothingToDelete
                : null;
  return {
    backupReady,
    blockedReason,
    deleteDisabled: deleteBlockedReason !== null,
    deleteHelp: deleteBlockedReason
      ?? "Choose how to delete these files: back up then delete, send them to the Recycle Bin, or delete them permanently. You confirm the exact number of files first.",
    backupDisabled: blockedReason !== null,
    moveDisabled: blockedReason !== null || !backupReady,
    backupHelp: blockedReason
      ?? (backupReady
        ? "Back up again to another folder. The newest backup is the one a move uses; the first one stays on disk."
        : "Choose a folder, then Code Hangar copies these files there and checks every copy. Your originals stay where they are."),
    moveHelp: blockedReason
      ?? (!backupReady
        ? "Back up first. A move needs a backup made for this check."
        : "Choose a recovery folder on the same drive as the project, then confirm. The files leave the project folder; nothing is deleted, and you can restore them from Recovery."),
    nextStep: busy
      ? "Wait for the current action to finish. Its result appears below."
      : !planReady
        ? "Next: run the cleanup check."
        : !linksComplete
          ? "Next: press Check again when the scan finishes."
          : planStale
            ? "Next: press Check again."
            : !backupReady
            ? deleteOffered ? "Next: choose how to free up space." : "Next: back up these files."
            : "Next: move them to a recovery folder."
  };
}

/** Under "Space you could free": what the number is, and what it leaves out. */
export const SPACE_ESTIMATE_NOTE = "About how much space cleaning this up could free. Shared, private and protected files aren't counted.";

export const SAFE_MANAGE_RISK_GUIDE = [
  {
    tier: "green",
    label: "Temporary files",
    summary: "Caches and temp files",
    detail: "Usually caches or temp files a tool can make again. Check that the folder doesn't hold work you want to keep."
  },
  {
    tier: "yellow",
    label: "Build and packages",
    summary: "Package caches and build output",
    detail: "Downloaded packages and build output. They can usually be made again, but look at them as part of the project."
  },
  {
    tier: "orange",
    label: "Generated, check first",
    summary: "Made by a tool, may still matter",
    detail: "Results, datasets, prompts and workflow files a tool made. They can still be valuable, so look before you clean up."
  },
  {
    tier: "red",
    label: "Shared",
    summary: "Something else uses these too",
    detail: "Another project, or a cache your whole PC uses, also uses these. They stay where they are and aren't counted as space you could free."
  },
  {
    tier: "black",
    label: "Private or protected",
    summary: "Contents hidden",
    detail: "Files that look like passwords or keys, and protected files. They aren't counted as space you could free, but a backup and move include them after a warning."
  }
] as const;

export function riskTierVisibility<T extends { count: number; physicalBytes?: number | null }>(tiers: T[]) {
  const active = tiers.filter((tier) => tier.count > 0 || (tier.physicalBytes ?? 0) > 0);
  return {
    active,
    clearCount: tiers.length - active.length
  };
}

export function safeManageAttentionCounts(
  plan: Pick<OperationPlan, "sharedAssets" | "danglingAfter" | "gitWarnings">,
  sensitiveProtectedCount: number
) {
  // A link already broken is listed apart: removing files doesn't break it, it is
  // broken now (first-use review, 27 Nov 2026).
  const brokenLinks = plan.danglingAfter.filter(isAlreadyBrokenLink).length;
  return {
    shared: plan.sharedAssets.length,
    dependents: plan.danglingAfter.length - brokenLinks,
    brokenLinks,
    sensitiveProtected: sensitiveProtectedCount,
    gitWarnings: plan.gitWarnings.length
  };
}

function plural(count: number, one: string, many = `${one}s`) {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`;
}

/**
 * Why "Files to back up and move" can be larger than the Ready line: private
 * and protected files stay unless the person ticks them in Delete, and a backup
 * and move can include them.
 */
export function privateNeverDeletedLine(count: number) {
  const one = count === 1;
  return `${plural(count, "private or protected file")} ${one ? "stays" : "stay"} unless you tick ${one ? "it" : "them"} in Delete. A backup and move can include ${one ? "it" : "them"}, so Files to back up and move can show ${one ? "1 more file" : `${count.toLocaleString()} more files`}.`;
}

/**
 * "Files elsewhere that only this uses", by the project that holds them. A
 * delete never reaches outside the folder checked, so each file is cleaned from
 * its own project: its button opens Review & clean there with the file chosen.
 */
function OrphanedElsewhere({ files, total, projectNameFor, cleanElsewhere }: {
  files: OrphanedFile[];
  total: number;
  projectNameFor: (projectId: number) => string | undefined;
  cleanElsewhere?: (file: OrphanedFile) => void;
}) {
  const byProject = new Map<number, OrphanedFile[]>();
  for (const file of files) byProject.set(file.projectId, [...(byProject.get(file.projectId) ?? []), file]);
  const listedBytes = files.reduce((sum, file) => sum + file.bytes, 0);
  return (
    <div className="orphaned-elsewhere" data-help="Files in other projects whose only known link is here. Deleting here never reaches outside this folder, so clean each one from its own project.">
      <strong>Files elsewhere that only this uses</strong>
      <p>They are in other projects, so they are cleaned there: the button opens Review &amp; clean in that project with the file chosen.{listedBytes < total ? ` The first ${files.length.toLocaleString()} are listed.` : ""}</p>
      {[...byProject.entries()].map(([projectId, group]) => (
        <div key={projectId} className="orphaned-elsewhere-group">
          <span className="orphaned-elsewhere-project">{projectNameFor(projectId) ?? "Another project"}</span>
          <ul>
            {group.map((file) => (
              <li key={file.nodeId}>
                <span title={file.path}>{file.path}</span>
                <small>{formatBytes(file.bytes)}</small>
                {cleanElsewhere ? (
                  <button type="button" className="secondary-button compact" data-help={`Open Review & clean in ${projectNameFor(projectId) ?? "that project"} with ${file.displayName} chosen. Checking changes nothing.`} onClick={() => cleanElsewhere(file)}>
                    Clean in {projectNameFor(projectId) ?? "its project"}
                  </button>
                ) : null}
              </li>
            ))}
          </ul>
        </div>
      ))}
    </div>
  );
}

/** "about 2.4 GB", "at least 2.4 GB" when the scan didn't finish, "0 B" when there is nothing. */
export function spaceEstimateLabel(bytes: number, partial: boolean) {
  if (partial) return `at least ${formatBytes(bytes)}`;
  return bytes > 0 ? `about ${formatBytes(bytes)}` : formatBytes(bytes);
}

/**
 * The next step, worked out from the counts on screen instead of one fixed
 * sentence. The order is: what blocks the check, what could break, what is
 * shared, what is private, Git work, an unfinished scan, and only then the
 * backup-then-move chain. It never calls anything safe to delete.
 */
export function cleanupNextStep({
  linksComplete,
  partial,
  counts,
  firstDependent = null,
  backupReady,
  mutationAvailable,
  moved = false,
  deleted = false,
  deleteOffered = false
}: {
  linksComplete: boolean;
  partial: boolean;
  /** `dependents` counts links that WOULD break; links already broken don't change the next step. */
  counts: { shared: number; dependents: number; sensitiveProtected: number; gitWarnings: number; brokenLinks?: number };
  /** The link that would break, when there is exactly one, so the step can name both files. */
  firstDependent?: DanglingAfter | null;
  backupReady: boolean;
  mutationAvailable: boolean;
  /** True once a move of this check's files finished. */
  moved?: boolean;
  /** True once a delete of this check's files finished. */
  deleted?: boolean;
  /** True when this build offers Delete… here. */
  deleteOffered?: boolean;
}): { title: string; detail: string; action: "recheck" | "attention" | "backup" | "move" | "recovery" | "choose" | null } {
  if (deleted) {
    return { title: "Done: the files are deleted", detail: "The result is under Free up space. To check this project again, press Check again.", action: "recheck" };
  }
  if (moved) {
    return { title: "Done: the files are in the recovery folder", detail: "Next: restore them or delete them permanently in Recovery. To check this project again, press Check again.", action: "recovery" };
  }
  if (!linksComplete) {
    return { title: "Next: wait for the link check", detail: "Code Hangar is still working out which files link to which. When the scan finishes, press Check again.", action: "recheck" };
  }
  if (counts.dependents > 0) {
    return counts.dependents === 1 && firstDependent
      ? { title: "Next: look at the link that would break", detail: `${dependentSentence(firstDependent)} Deleting or moving it would leave that link pointing nowhere.`, action: "attention" }
      : { title: `Next: look at the ${plural(counts.dependents, "link")} that would break`, detail: "Each one is in another file and points to a file in this check. Deleting or moving that file would leave the link pointing nowhere.", action: "attention" };
  }
  if (counts.shared > 0) {
    return { title: `Next: look at the ${plural(counts.shared, "shared file")}`, detail: "Something else uses them too, so they stay where they are.", action: "attention" };
  }
  if (counts.sensitiveProtected > 0) {
    return { title: `Next: check the ${plural(counts.sensitiveProtected, "private or protected file")}`, detail: "A backup includes them, so anyone who can open the backup folder can read them.", action: "attention" };
  }
  if (counts.gitWarnings > 0) {
    return { title: `Next: read the ${plural(counts.gitWarnings, "Git note")}`, detail: "There may be work that isn't saved in a commit yet. Check it in Git before you clean up.", action: "attention" };
  }
  if (partial) {
    return { title: "Nothing flagged so far", detail: "This project wasn't fully scanned, so some files may not be counted yet. Re-scan it, then press Check again.", action: "recheck" };
  }
  if (!mutationAvailable) {
    return { title: "Nothing flagged", detail: "That makes it easier to decide, but it isn't proof that anything should be removed. This version of Code Hangar doesn't include file actions.", action: null };
  }
  if (backupReady) {
    return { title: "Next: move them to a recovery folder", detail: "Your backup is done and every copy was checked.", action: "move" };
  }
  if (deleteOffered) {
    return { title: "Nothing flagged. Next: choose how to free up space", detail: "Delete the files, or move them to a recovery folder. Or leave everything as it is: nothing happens unless you choose.", action: "choose" };
  }
  return { title: "Nothing flagged. Next: back up these files", detail: "Or leave everything as it is: nothing happens unless you choose.", action: "backup" };
}

/** Plain words for a protection tag: a private file, or a protected rule such as no_preview. */
export function protectionTagLabel(tag: string) {
  const normalized = tag.trim().toLocaleLowerCase();
  if (normalized === "sensitive") return "private";
  if (normalized === "no_preview") return "protected: contents hidden";
  return `protected (${tag})`;
}

function removalStepLine(state: RemovalStepState, place: string, waitingForUnsaved: boolean | undefined) {
  if (state === "done") return `Removed from ${place}`;
  if (state === "failed") return `Still in ${place}: removing it didn't work`;
  return waitingForUnsaved ? `Still in ${place}: it has unsaved changes. Save or discard them first.` : `Still in ${place}`;
}

/**
 * Whether a refused cleanup check is waiting for a project folder to be scanned. The
 * refusal names one folder at a time (hangar-db `ensure_relationship_inputs_stable`:
 * "… isn't up to date … Let that scan finish, or re-scan …"), so with several folders
 * never scanned the person would re-scan them one by one. One button scans them all.
 */
export function cleanupCheckWaitsForScan(failure: string): boolean {
  // The pause refusal is asked first: a folder whose own name holds "re-scan" must not
  // turn it into the other one.
  return !cleanupCheckWaitsForPause(failure) && /isn['’]t up to date/.test(failure) && /re-scan/i.test(failure);
}

/**
 * The other refusal: a folder with more items than one scan reads. Scanning it again
 * reads the same part, so the refusal says to pause it in Settings › Project folders
 * (hangar-db, same function), and the page offers the way there instead of a re-scan.
 */
export function cleanupCheckWaitsForPause(failure: string): boolean {
  return /isn['’]t up to date/.test(failure) && /pause .+ in Settings › Project folders/.test(failure);
}

export function ReviewImpactView({
  planTargetNode,
  setPlanTargetNode,
  selectedProject,
  selectedProjectId,
  preview,
  openFolder = null,
  planJobId,
  planJobStatus,
  planLoading,
  planFailure = null,
  onRescanAllFolders,
  onOpenProjectFolders,
  operationPlan,
  setOperationPlan,
  riskReport,
  setRiskReport,
  reportLoading,
  reportError = null,
  advancedMode,
  mutationAvailable,
  temporaryLook = false,
  mutationBackupId = null,
  mutationBackupLevel,
  setMutationBackupLevel,
  mutationAllowSameVolume,
  mutationIncludeProtected = false,
  setMutationAllowSameVolume,
  mutationBusy,
  mutationMessage,
  mutationProgress,
  cancelMutation,
  lastMutationMove,
  lastMutationStep = null,
  setPlanJobId,
  setPlanJobStatus,
  setPlanLoading,
  setStatusText,
  buildPreviewPlan,
  cancelPreviewPlan,
  exportRiskReport,
  runMutationBackup,
  unlinkOutdatedBackup,
  runMutationMove,
  selectProject,
  showDiscover,
  showRecovery,
  projectNameFor = () => undefined,
  cleanElsewhere,
  setOrphanScope,
  setOrphanMode,
  setOrphanAutoRunSeq,
  pendingRemoval = null,
  removalResult = null,
  removalFinishing = false,
  onCancelRemoval,
  onFinishRemoval,
  onDismissRemovalResult,
  onOpenDelete,
  recoveryPending = false,
  lastReviewDelete = null,
  onOpenBackupFolder,
  onOpenRecycleBin,
  onRemoveMissingProject,
  onDismissDeleteResult
}: {
  planTargetNode: PlanTarget | null;
  setPlanTargetNode: (target: PlanTarget | null) => void;
  selectedProject: ProjectSummary | null;
  selectedProjectId: number | null;
  preview: FilePreview | null;
  /** The folder open in Files, if any: Review & clean can check just that folder. */
  openFolder?: { nodeId: number; label: string; projectId: number } | null;
  planJobId: string | null;
  planJobStatus: PlanPreviewStatus | null;
  planLoading: boolean;
  /** Why the last check didn't run or finish (null when it did, or none was tried). */
  planFailure?: string | null;
  /** Scans every active project folder: the way past a check refused because a folder isn't up to date. */
  onRescanAllFolders?: () => void;
  /** Opens Settings › Project folders: where a folder with too many items is paused. */
  onOpenProjectFolders?: () => void;
  operationPlan: OperationPlan | null;
  setOperationPlan: (plan: OperationPlan | null) => void;
  riskReport: RiskReport | null;
  setRiskReport: (report: RiskReport | null) => void;
  reportLoading: boolean;
  /** Why saving the cleanup report failed, or null. */
  reportError?: string | null;
  advancedMode: boolean;
  mutationAvailable: boolean;
  /** A folder outside the projects: deleting there is only Back up, then delete. */
  temporaryLook?: boolean;
  mutationBackupId?: number | null;
  mutationBackupLevel: "minimal" | "standard" | "full";
  setMutationBackupLevel: (value: "minimal" | "standard" | "full") => void;
  mutationAllowSameVolume: boolean;
  mutationIncludeProtected?: boolean;
  setMutationAllowSameVolume: (value: boolean) => void;
  mutationBusy: boolean;
  mutationMessage: string | null;
  /** Live per-file progress while a backup or move runs; null otherwise. */
  mutationProgress: MutationProgress | null;
  cancelMutation: () => void;
  lastMutationMove: MutationMoveSummary | null;
  /** The Free up space step that ran last, set by every way of starting a backup or a move. */
  lastMutationStep?: FreeSpaceStep | null;
  setPlanJobId: (value: string | null) => void;
  setPlanJobStatus: (value: PlanPreviewStatus | null) => void;
  setPlanLoading: (value: boolean) => void;
  setStatusText: (value: string) => void;
  buildPreviewPlan: (nodeId?: number) => void;
  cancelPreviewPlan: () => void;
  exportRiskReport: () => void;
  runMutationBackup: () => void;
  /** Unlinks this check's backup once a refusal says the check is out of date, so Check again works. */
  unlinkOutdatedBackup?: () => void;
  runMutationMove: () => void;
  selectProject: (projectId: number) => void;
  showDiscover: (view: DiscoverView) => void;
  showRecovery: () => void;
  /** A project's name, for "Files elsewhere that only this uses". */
  projectNameFor?: (projectId: number) => string | undefined;
  /** Open Review & clean in the project that holds this file, with the file chosen. */
  cleanElsewhere?: (file: OrphanedFile) => void;
  setOrphanScope: (value: "current" | "all") => void;
  setOrphanMode: (value: "lost" | "assets") => void;
  setOrphanAutoRunSeq: Dispatch<SetStateAction<number>>;
  /** A "Remove project" that finishes after this project's files have moved. */
  pendingRemoval?: PendingProjectRemoval | null;
  /** What happened to the lists after that move. */
  removalResult?: ProjectRemovalResult | null;
  removalFinishing?: boolean;
  onCancelRemoval?: () => void;
  onFinishRemoval?: () => void;
  onDismissRemovalResult?: () => void;
  /** Opens the Delete dialog for this check. Absent: this build doesn't offer Delete… here. */
  onOpenDelete?: () => void;
  /** An earlier file action didn't finish, so Delete… waits until it's settled. */
  recoveryPending?: boolean;
  /** The last Review & clean delete of this check, for the result card. */
  lastReviewDelete?: { summary: DeleteSummary; context: ReviewDeleteResultContext } | null;
  /** Opens that delete's backup folder in File Explorer (the folder comes from Code Hangar's records). */
  onOpenBackupFolder?: (backupId: number) => void;
  /** Opens the Windows Recycle Bin. */
  onOpenRecycleBin?: () => void;
  /** Removes a project whose folder the delete emptied from Code Hangar's list. */
  onRemoveMissingProject?: () => void;
  onDismissDeleteResult?: () => void;
}) {
  const [resultView, setResultView] = useState<SafeManageResultView>("summary");
  const linksComplete = operationPlan ? operationPlan.relationshipEvidenceComplete : true;
  const moveOutcome = lastMutationMove ? mutationMoveOutcome(lastMutationMove) : null;
  // After a finished move the files are no longer where this check found them,
  // so another backup waits for Check again (the backend would refuse it too).
  const movedSinceCheck = Boolean(lastMutationMove && moveOutcome && !moveOutcome.stopped && lastMutationMove.moved > 0);
  // Any delete that reached a file leaves this check out of date, stopped or not.
  const deletedSinceCheck = Boolean(lastReviewDelete && (lastReviewDelete.summary.doneFiles > 0 || lastReviewDelete.summary.outcomeUnknown));
  const deleteOffered = Boolean(onOpenDelete);
  const actions = safeManageActionState({
    planReady: Boolean(operationPlan),
    backupId: mutationBackupId,
    busy: mutationBusy,
    linksComplete,
    planStale: (operationPlan?.planStale ?? false) || movedSinceCheck || deletedSinceCheck,
    partialScan: operationPlan?.partialFootprint ?? false,
    recoveryPending,
    // A folder kept as one item (node_modules and the like) can be included when deleting.
    deletableFiles: operationPlan?.mutationScope ? operationPlan.mutationScope.fileCount + deletableUnlistedCount(operationPlan.mutationScope) : null,
    nothingToDelete: nothingToDeleteReason(operationPlan?.mutationScope),
    deleteOffered
  });
  const deleteOutcome = lastReviewDelete ? reviewDeleteOutcome(lastReviewDelete.summary, lastReviewDelete.context) : null;
  const deleteBackupId = lastReviewDelete?.summary.backup?.id ?? null;
  const hasExportablePreview = Boolean(operationPlan && riskReport);
  // Checking again was blocked whenever a check existed, which was protecting
  // something real — a new check renews the review scope and that discards a
  // backup already made for it — but it also built a dead end. A re-scan
  // leaves the loaded check out of date; the backup then refuses; and the only
  // control that rebuilds it was disabled BECAUSE a check existed.
  //
  // So block it only where the protection actually applies: once a backup is
  // bound to this check. Before that there is nothing to lose, and checking
  // changes nothing.
  //
  // One dead end was left: files change after the backup, and a second Back up…
  // or a Jev question is refused with "Press Check again" while this button is
  // still disabled. Those refusals now unlink the backup (App's backup catch and
  // unlinkOutdatedBackup below), since a backup of an out-of-date check can't be
  // used to move anyway, and that brings Check again back.
  const backupBound = mutationBackupId !== null;
  const calculateDisabled = mutationBusy || planLoading || backupBound;
  const calculateHelp = mutationBusy
    ? "Wait for the current backup or move to finish before checking again."
    : backupBound
    ? "This check has a backup linked to it. Checking again would unlink that backup, so moving would need a new one. Your backup files stay on disk."
    : hasExportablePreview
    ? "Check again, for example after a re-scan or when files changed since this check. Checking changes nothing."
    : "Check what this project or file uses, shares and keeps private. Checking changes nothing.";
  const wholeProjectActive = planTargetNode === null;
  const openFileActive = Boolean(preview && planTargetNode?.nodeId === preview.nodeId);
  // A folder of the project being checked; cleaning up is mostly folders (old output, logs, builds).
  const folderChoice = openFolder && openFolder.projectId === selectedProjectId ? openFolder : null;
  const openFolderActive = Boolean(folderChoice && planTargetNode?.nodeId === folderChoice.nodeId);
  const targetName = planTargetNode ? planTargetNode.label : selectedProject?.name ?? "No project chosen yet";
  const targetKindLabel = !planTargetNode
    ? "Whole project"
    : planTargetNode.kind === "file"
      ? "This file"
      : planTargetNode.kind === "directory"
        ? "This folder"
        : planTargetNode.kind === "project"
          ? "Whole project"
          : planTargetNode.kind;
  // The space figures name what was checked, so a file or folder check never
  // says "project".
  const targetNoun = !planTargetNode || planTargetNode.kind === "project"
    ? "project"
    : planTargetNode.kind === "file"
      ? "file"
      : planTargetNode.kind === "directory"
        ? "folder"
        : "item";
  const ownedSpaceWords = targetNoun === "file"
    ? {
      help: "The space this file uses, if nothing else uses it, as far as Code Hangar can tell.",
      note: "Nothing else uses it",
      elsewhereHelp: "Files elsewhere whose only known link is this file. This backup and move don't include them."
    }
    : {
      help: `Files inside this ${targetNoun} that nothing else uses, as far as Code Hangar can tell.`,
      note: `Only this ${targetNoun} uses these`,
      elsewhereHelp: `Files outside this ${targetNoun} whose only known link is inside it. This backup and move don't include them.`
    };
  // A check that was refused or failed says so here, with its reason on the page: the
  // status bar alone cut the reason after a few words and the page still read "Not checked yet".
  const checkFailure = !planLoading && !operationPlan ? planFailure : null;
  const statusLabel = planLoading
    ? "Checking…"
    : operationPlan
      ? "Checked"
      : checkFailure
        ? "Couldn’t check"
        : "Not checked yet";
  const sensitiveProtectedItems = operationPlan
    ? sensitiveProtectedRows(operationPlan.sensitiveFiles, operationPlan.protectedHits)
    : [];
  const reportedRiskTiers = new Map((riskReport?.riskCounts ?? []).map((risk) => [risk.tier, risk]));
  const riskTiers = riskReport ? [
    ...SAFE_MANAGE_RISK_GUIDE.map((guide) => ({
      ...(reportedRiskTiers.get(guide.tier) ?? { tier: guide.tier, count: 0, physicalBytes: 0 }),
      guide
    })),
    ...riskReport.riskCounts
      .filter((risk) => !SAFE_MANAGE_RISK_GUIDE.some((entry) => entry.tier === risk.tier))
      .map((risk) => ({ ...risk, guide: undefined }))
  ] : [];
  const visibleRiskTiers = riskTierVisibility(riskTiers);
  const attentionCounts = operationPlan
    ? safeManageAttentionCounts(operationPlan, sensitiveProtectedItems.length)
    : { shared: 0, dependents: 0, brokenLinks: 0, sensitiveProtected: 0, gitWarnings: 0 };
  const wouldBreak = operationPlan ? operationPlan.danglingAfter.filter((item) => !isAlreadyBrokenLink(item)) : [];
  const alreadyBroken = operationPlan ? operationPlan.danglingAfter.filter(isAlreadyBrokenLink) : [];
  const hasAttentionDetail = Object.values(attentionCounts).some((count) => count > 0);
  const attentionTotal = Object.values(attentionCounts).reduce((sum, count) => sum + count, 0);
  const attentionBreakdown = [
    attentionCounts.dependents > 0 ? `${attentionCounts.dependents} would break` : null,
    attentionCounts.brokenLinks > 0 ? alreadyBrokenCountLabel(alreadyBroken) : null,
    attentionCounts.shared > 0 ? `${attentionCounts.shared} shared` : null,
    attentionCounts.sensitiveProtected > 0 ? `${attentionCounts.sensitiveProtected} private or protected` : null,
    attentionCounts.gitWarnings > 0 ? `${plural(attentionCounts.gitWarnings, "Git note")}` : null
  ].filter((part): part is string => Boolean(part)).join(" · ");
  const clearedAttentionLabels = operationPlan ? [
    attentionCounts.shared === 0 ? "shared files" : null,
    attentionCounts.dependents === 0 ? "files that would break" : null,
    attentionCounts.sensitiveProtected === 0 ? "private or protected files" : null,
    attentionCounts.gitWarnings === 0 ? "Git notes" : null
  ].filter((label): label is string => Boolean(label)) : [];
  const advancedPrompt = safeManageAdvancedPrompt(advancedMode);
  // The Details tab is a view of this page only. It no longer switches the
  // whole app to Detailed view, which changed other screens without asking.
  const showDetails = () => {
    setResultView("details");
    setStatusText("Showing every path and reason behind this cleanup check.");
  };
  const scope = operationPlan?.mutationScope ?? null;
  const scopeFileCount = scope ? scope.fileCount + (mutationIncludeProtected ? scope.protectedFileCount : 0) : 0;
  const scopeBytes = scope ? scope.fileBytes + (mutationIncludeProtected ? scope.protectedFileBytes : 0) : 0;
  const protectedInScope = scope && mutationIncludeProtected ? scope.protectedFileCount : 0;
  const nextStep = operationPlan ? cleanupNextStep({
    linksComplete,
    partial: operationPlan.partialFootprint || operationPlan.recoverableBytes.partial,
    counts: attentionCounts,
    firstDependent: wouldBreak[0] ?? null,
    backupReady: actions.backupReady,
    mutationAvailable,
    moved: movedSinceCheck,
    deleted: deletedSinceCheck,
    deleteOffered
  }) : null;
  const moveOutcomeText = lastMutationMove ? mutationMoveCompletionMessage(lastMutationMove) : null;
  const visibleMessage = mutationMessage && mutationMessage !== moveOutcomeText ? mutationMessage : null;
  // The step that ran last, so its result shows inside that step instead of at
  // the bottom of the page. App records it, so the moment after a backup and the
  // command palette place their messages the same way as the step buttons.
  const messageStep: FreeSpaceStep | null = lastMutationStep ?? (moveOutcome ? "move" : null);
  const pressBackup = () => {
    void runMutationBackup();
  };
  const pressMove = () => {
    void runMutationMove();
  };
  const backupStatus = mutationProgress?.phase === "backup"
    ? "Backing up…"
    : actions.backupReady
      ? `Backup #${mutationBackupId} done: every copy checked.`
      : actions.blockedReason ?? "Ready.";
  const moveStatus = mutationProgress?.phase === "move"
    ? "Moving…"
    : moveOutcome
      ? moveOutcome.stopped ? "You stopped the move." : `${moveOutcome.title}.`
      : actions.blockedReason ?? (actions.backupReady ? "Ready." : "Back up first.");
  const showRemovalBanner = Boolean(pendingRemoval && pendingRemoval.project.id === selectedProjectId && !removalResult);
  const pendingRemovalApps = pendingRemoval ? projectRemovalAppNames(pendingRemoval.project) : [];
  const pendingRemovalPlaces = pendingRemoval ? [
    pendingRemoval.fromApps ? (pendingRemovalApps.length ? pendingRemovalApps.join(", ") : "its AI apps") : null,
    pendingRemoval.fromHangar ? "Code Hangar" : null
  ].filter((place): place is string => Boolean(place)).join(" and ") : "";
  const removalApps = removalResult ? projectRemovalAppNames(removalResult.project) : [];

  useEffect(() => {
    setResultView("summary");
  }, [operationPlan]);

  // A delete or move result can render far below the fold; show it once it appears.
  const deleteResultRef = useRef<HTMLDivElement>(null);
  const moveResultRef = useRef<HTMLDivElement>(null);
  useRevealNewResult(lastReviewDelete, deleteResultRef);
  useRevealNewResult(lastMutationMove, moveResultRef);

  const stepMessage = (step: FreeSpaceStep) => (
    <>
      {mutationProgress && (mutationProgress.phase === step || (step === "delete" && mutationProgress.phase === "recycle")) ? <MutationProgressPanel progress={mutationProgress} onCancel={cancelMutation} /> : null}
      {visibleMessage && messageStep === step ? <p className="mutation-message" role="status" aria-live="polite" data-help="The result of your last backup or move.">{visibleMessage}</p> : null}
    </>
  );

  return (
    <section className="pane-section compact safe-manage">
      <header className="safe-manage-header" data-help="A cleanup check reads Code Hangar's list to show what belongs only to this project, what else uses it and what's private. It changes nothing and contacts no online service. A '+' means the scan didn't finish, so the real number may be larger.">
        <div className="safe-manage-heading">
          <span className="safe-manage-heading-icon"><ListChecks size={17} /></span>
          <div>
            <span>Review &amp; clean</span>
            <div className="heading-with-help">
              <h1>Cleanup check</h1>
              <ConceptHelp concept="safeManage" />
            </div>
          </div>
        </div>
        <p>See what belongs only to this project, what else uses it and what's private, before you decide what to keep.</p>
        <div className="safe-manage-assurances" aria-label="What a cleanup check does">
          <span><ShieldCheck size={13} /> <Term help={TERM_HELP.privateAndProtected}>Private and protected files</Term> aren't in the estimate</span>
          <span><CheckCircle2 size={13} /> Checking changes nothing</span>
        </div>
      </header>

      <div className="plan-workflow">
        {removalResult ? (
          <section className="removal-checklist" role="status" aria-live="polite" data-help="What happened to this project after its files moved: which lists it was removed from, and what's still waiting.">
            <strong>Removing {removalResult.project.name}</strong>
            <ul>
              <li className="done">{removalResult.filesAction === "delete" ? `Files deleted (${plural(removalResult.filesMoved, "file")})` : `Files moved to the recovery folder (${plural(removalResult.filesMoved, "file")})`}</li>
              {removalResult.apps !== "not-asked" ? (
                <li className={removalResult.apps}>{removalStepLine(removalResult.apps, removalApps.length ? removalApps.join(", ") : "its AI apps", false)}</li>
              ) : null}
              {removalResult.hangar !== "not-asked" ? (
                <li className={removalResult.hangar}>{removalStepLine(removalResult.hangar, "Code Hangar", removalResult.waitingForUnsaved)}</li>
              ) : null}
            </ul>
            <div className="button-row">
              {removalResultNeedsFinish(removalResult) && onFinishRemoval ? (
                <button type="button" className="action-button" disabled={removalFinishing} data-help={removalResult.filesAction === "delete" ? "Finishes removing this project from the lists you chose. Its files are already deleted." : "Finishes removing this project from the lists you chose. Its files are already in the recovery folder and don't change."} onClick={onFinishRemoval}>
                  {removalFinishing ? "Removing…" : "Remove from lists"}
                </button>
              ) : null}
              <button type="button" className="secondary-button" data-help="Opens Recovery, where you can restore the moved files or delete them permanently." onClick={showRecovery}>Open Recovery</button>
              {onDismissRemovalResult ? (
                <button type="button" className="secondary-button" data-help="Hide this checklist. Nothing changes." onClick={onDismissRemovalResult}>Close</button>
              ) : null}
            </div>
          </section>
        ) : null}
        {showRemovalBanner && pendingRemoval ? (
          <section className="removal-pending" role="status" data-help="You chose to remove this project. The list removals wait until all its files have moved.">
            <strong>Removing {pendingRemoval.project.name}</strong>
            <span>
              {pendingRemoval.filesAction === "delete"
                ? pendingRemovalPlaces
                  ? `After all its files are deleted and its folder is empty, it's also removed from ${pendingRemovalPlaces}. If the delete stops early or leaves items behind, it stays listed.`
                  : "Press Delete… below and choose how to delete its files."
                : pendingRemovalPlaces
                  ? `After all its files move to a recovery folder and its folder is empty, it's also removed from ${pendingRemovalPlaces}. If the move stops early or leaves items behind, it stays listed.`
                  : "Back it up, then move its files to a recovery folder."}
            </span>
            {onCancelRemoval ? (
              <button type="button" className="secondary-button slim" data-help="Stop removing this project from the lists. The check and any backup stay; nothing is removed." onClick={onCancelRemoval}>Cancel removal</button>
            ) : null}
          </section>
        ) : null}

        {/* Step 1 — choose what to check; the check starts by itself on arrival */}
        <section className="plan-step" data-help="Choose what to check: the whole project, the open file or the folder open in Files. The check reads Code Hangar's list only. Checking changes nothing.">
          <div className="safe-manage-step">
            <div className="heading-with-help">
              <h3>What to check</h3>
              <ConceptHelp concept="whatToCheck" />
            </div>
            <span className={`safe-manage-status ${operationPlan ? "ready" : ""}`} data-help="Whether this project or file has been checked yet.">{statusLabel}</span>
          </div>
          <div className="plan-target">
            <span className="plan-target-label">
              Checking <strong>{targetName}</strong>
              <small>{targetKindLabel}</small>
            </span>
            <div className="plan-target-actions" role="group" aria-label="What to check">
              <button type="button" className={wholeProjectActive ? "active" : ""} aria-pressed={wholeProjectActive} disabled={mutationBusy || !selectedProjectId || wholeProjectActive} data-help={mutationBusy ? "Wait for the current backup or move to finish before changing what to check." : wholeProjectActive ? "The whole project is already what's being checked." : backupBound ? "Check the whole project instead. The backup you made stays on disk, but moving will need a new backup for the new check." : "Check the whole project instead. Checking changes nothing."} onClick={() => {
                if (planJobId) void api.operationPlanCancel(planJobId);
                setPlanTargetNode(null);
                setOperationPlan(null);
                setRiskReport(null);
                setPlanJobId(null);
                setPlanJobStatus(null);
                setPlanLoading(false);
                setStatusText("Checking the whole project instead.");
              }}>Whole project</button>
              <button type="button" className={openFileActive ? "active" : ""} aria-pressed={openFileActive} disabled={mutationBusy || !preview || openFileActive} data-help={mutationBusy ? "Wait for the current backup or move to finish before changing what to check." : !preview ? "Open a file in the project first, then you can check just that file." : openFileActive ? "This file is already what's being checked." : backupBound ? "Check just the open file instead. The backup you made stays on disk, but moving will need a new backup for the new check." : "Check just the file that's open. Checking changes nothing."} onClick={() => {
                if (!preview) return;
                if (planJobId) void api.operationPlanCancel(planJobId);
                setPlanTargetNode({ nodeId: preview.nodeId, label: preview.displayName, kind: "file" });
                setOperationPlan(null);
                setRiskReport(null);
                setPlanJobId(null);
                setPlanJobStatus(null);
                setPlanLoading(false);
                setStatusText(`Checking the open file ${preview.displayName} instead.`);
              }}>{preview ? `This file: ${preview.displayName}` : "This file"}</button>
              {folderChoice ? (
                <button type="button" className={openFolderActive ? "active" : ""} aria-pressed={openFolderActive} disabled={mutationBusy || openFolderActive} data-help={mutationBusy ? "Wait for the current backup or move to finish before changing what to check." : openFolderActive ? "This folder is already what's being checked." : backupBound ? "Check just this folder instead. The backup you made stays on disk, but moving will need a new backup for the new check." : "Check just the folder open in Files, and everything in it. Checking changes nothing."} onClick={() => {
                  if (planJobId) void api.operationPlanCancel(planJobId);
                  setPlanTargetNode({ nodeId: folderChoice.nodeId, label: folderChoice.label, kind: "directory" });
                  setOperationPlan(null);
                  setRiskReport(null);
                  setPlanJobId(null);
                  setPlanJobStatus(null);
                  setPlanLoading(false);
                  setStatusText(`Checking the folder ${folderChoice.label} instead.`);
                }}>{`This folder: ${folderChoice.label}`}</button>
              ) : null}
            </div>
          </div>
          <div className="button-row">
            <button className="action-button" type="button" disabled={calculateDisabled} data-help={calculateHelp} onClick={() => void buildPreviewPlan()}>
              {planLoading ? "Checking…" : hasExportablePreview ? "Check again" : "Run cleanup check"}
            </button>
            <button className="secondary-button" type="button" disabled={!planJobId || planJobStatus?.state === "cancelling"} data-help="Stops the cleanup check at its next safe point. Checking changes nothing, so stopping changes nothing either." onClick={() => void cancelPreviewPlan()}>
              {planJobStatus?.state === "cancelling" ? "Stopping…" : "Stop"}
            </button>
            <button className="secondary-button" type="button" disabled={reportLoading || !operationPlan} data-help="Saves this check's findings to a file you choose (JSON, a format other programs can read). It writes only that file and changes nothing else." onClick={() => void exportRiskReport()}>
              {reportLoading ? "Saving…" : "Save report…"}
            </button>
          </div>
          {reportError ? (
            <p className="scan-error result-empty" role="alert">{reportError}</p>
          ) : null}
          {planLoading ? (
            <p className="plan-progress" data-help="The check runs in the background. You can keep working, or press Stop.">
              {planJobStatus?.message ?? "Starting the check…"}
            </p>
          ) : null}
          {checkFailure ? (
            <>
              <p className="scan-error result-empty" role="alert">{checkFailure}</p>
              {onRescanAllFolders && cleanupCheckWaitsForScan(checkFailure) ? (
                <div className="button-row">
                  <button type="button" className="secondary-button" onClick={onRescanAllFolders} data-help="Scans every project folder that isn't paused, so none is left out of date. Scanning only reads your files. When it finishes, press Run cleanup check again.">
                    Re-scan all project folders
                  </button>
                </div>
              ) : onOpenProjectFolders && cleanupCheckWaitsForPause(checkFailure) ? (
                <div className="button-row">
                  <button type="button" className="secondary-button" onClick={onOpenProjectFolders} data-help="Opens Settings › Project folders, where Pause scanning takes that folder out of the checks. Pausing keeps what was read and never touches its files.">
                    Open Project folders
                  </button>
                </div>
              ) : null}
            </>
          ) : !operationPlan && !planLoading ? (
            <p className="muted result-empty">Not checked yet. Press <strong>Run cleanup check</strong> to start. It changes nothing.</p>
          ) : null}
        </section>

        {/* Step 2 — results, only once a check exists */}
        {operationPlan ? (
          <>
            <nav className="safe-manage-result-tabs" role="tablist" aria-label="Cleanup check results">
              <button type="button" role="tab" aria-selected={resultView === "summary"} className={resultView === "summary" ? "active" : ""} data-help="The space estimate, what's flagged and what to do next." onClick={() => setResultView("summary")}>
                <span>Summary</span><small>Start here</small>
              </button>
              <button type="button" role="tab" aria-selected={resultView === "attention"} className={resultView === "attention" ? "active" : ""} data-help="Why Code Hangar is being careful: counts per group and how sure each finding is." onClick={() => setResultView("attention")}>
                <span>Things to look at ({attentionTotal})</span><small>{attentionTotal > 0 ? attentionBreakdown : "Nothing flagged"}</small>
              </button>
              <button type="button" role="tab" aria-selected={resultView === "details"} className={resultView === "details" ? "active" : ""} data-help="Every path and reason behind the counts. This doesn't change the rest of the app." onClick={showDetails}>
                <span>Details</span><small>Every path and reason</small>
              </button>
            </nav>
            {resultView !== "summary" ? (
              <p className="safe-manage-result-guide">
                {resultView === "attention"
                  ? "Why Code Hangar is being careful here. Nothing on this tab is advice to delete."
                  : "Every path and reason behind the counts. Look at shared files and files in other projects before you back up or move."}
              </p>
            ) : null}
            {resultView === "summary" ? (
            <section className="plan-step" data-help="How much space you could free, and what the estimate leaves out: shared, private and protected files. A '+' or 'at least' means the scan didn't finish, so the real number may be larger.">
              <div className="safe-manage-metric-grid">
                <div className="primary" data-help="A rough idea of the space you'd get back. It leaves out anything shared, private or protected. It's not the size of the backup or the move.">
                  <span><Term help={TERM_HELP.spaceYouCouldFree}>Space you could free</Term></span>
                  <strong>{linksComplete ? <CountUp value={operationPlan.recoverableBytes.total} startFrom={0} format={(bytes) => spaceEstimateLabel(bytes, operationPlan.recoverableBytes.partial)} /> : "Not known yet"}</strong>
                  <small>{linksComplete ? SPACE_ESTIMATE_NOTE : "Code Hangar is still working out which files link to which"}</small>
                  {linksComplete && scope && scope.protectedFileBytes > 0 ? (
                    <small className="space-also-includable">Plus {formatBytes(scope.protectedFileBytes)} in private and protected files, which you can tick in Delete.</small>
                  ) : null}
                </div>
                <div data-help={ownedSpaceWords.help}>
                  <span>From this {targetNoun}</span>
                  <strong>{linksComplete ? `${formatBytes(operationPlan.recoverableBytes.owned)}${operationPlan.recoverableBytes.partial ? "+" : ""}` : "Not known yet"}</strong>
                  <small>{ownedSpaceWords.note}</small>
                </div>
                <div data-help={ownedSpaceWords.elsewhereHelp}>
                  <span><Term help={TERM_HELP.filesElsewhere}>Files elsewhere that only this uses</Term></span>
                  <strong>{linksComplete ? formatBytes(operationPlan.recoverableBytes.orphanedOnRemoval) : "Not known yet"}</strong>
                  <small>{(operationPlan.orphanedFiles?.length ?? 0) > 0 ? "In other projects: clean them there, listed below." : "Not moved here. Check them separately."}</small>
                </div>
              </div>
              {linksComplete && operationPlan.orphanedFiles && operationPlan.orphanedFiles.length > 0 ? (
                <OrphanedElsewhere files={operationPlan.orphanedFiles} total={operationPlan.recoverableBytes.orphanedOnRemoval} projectNameFor={projectNameFor} cleanElsewhere={cleanElsewhere} />
              ) : null}
              {scope ? (
                <div className="plan-warning">
                  <strong><Term help={TERM_HELP.filesToBackUpAndMove}>Files to back up and move</Term>: {plural(scopeFileCount, "file")} ({formatBytes(scopeBytes)})</strong>
                  <p>
                    {protectedInScope > 0 ? `That includes ${plural(protectedInScope, "private or protected file")}; you'll be warned before they're copied. ` : ""}
                    Each file is checked again before it's copied or moved. The estimate above counts space on disk, so it can differ.
                  </p>
                  {scope.retainedCount > 0 ? <>
                    <p>{retainedItemsPhrase(scope)} {scope.retainedCount === 1 ? "stays where it is" : "stay where they are"} and won't be backed up or moved. Because of them, the project folder stays, and the project stays in your AI apps and in Code Hangar.</p>
                    {retainedBreakdown(scope).unlisted > 0 ? <p>{unlistedFoldersLine(scope)}</p> : null}
                    <ul>{scope.retainedPaths.map((path) => <li key={path}>{path}</li>)}</ul>
                    {scope.retainedCount > scope.retainedPaths.length ? <p>…and more. Not all are shown.</p> : null}
                  </> : null}
                </div>
              ) : null}
              <div className="safe-manage-facts">
                <span><small>Checking</small><strong>{operationPlan.target.displayName}</strong></span>
                <span data-help="Whether the project was fully scanned. If not, the numbers are 'at least' and the real ones may be larger."><small>Scan</small><strong>{operationPlan.partialFootprint ? <Term help={TERM_HELP.notFullyScanned}>Not fully scanned</Term> : "Fully scanned"}</strong></span>
                <span data-help="Before backing up or moving, Code Hangar works out which files link to which. Backup and move wait until that's done."><small><Term help={TERM_HELP.linkCheck}>Link check</Term></small><strong>{linksComplete ? "Done" : "Still running"}</strong></span>
                <span data-help="The cleanup check works only with Code Hangar's list on this PC. It doesn't contact or change any online service."><small>Online services</small><strong>{operationPlan.externalServicesUnaffected ? "Never contacted" : "Can't tell"}</strong></span>
              </div>
              {!linksComplete ? (
                <div className="plan-value-note">
                  <span>Code Hangar is still working out which files link to which. Until it's done, empty lists don't mean "none", the space estimate isn't known, and backup and move wait.</span>
                  <button type="button" className="secondary-button slim" disabled={calculateDisabled} data-help={calculateHelp} onClick={() => void buildPreviewPlan()}>Check again</button>
                </div>
              ) : null}
              <div className={`safe-manage-outcome ${attentionTotal > 0 ? "attention" : "clear"}`}>
                <strong>{attentionTotal > 0 ? `${plural(attentionTotal, "thing")} to look at` : "Nothing flagged"}</strong>
                <span>{attentionTotal > 0 ? attentionBreakdown : "That makes it easier to decide, but it isn't proof that anything should be removed."}</span>
              </div>
              <div className="plan-related" data-help="Files with no known links are a hint, not proof: another program may still need them.">
                <div>
                  <strong>Files with no known links</strong>
                  <span>Look for files in this project that nothing links to. That's a hint, not proof that they're unused.</span>
                </div>
                <button type="button" className="secondary-button" data-help="Opens Files with no known links for this project and starts the search. It changes nothing." onClick={() => {
                  const projectId = operationPlan.target.projectId ?? selectedProjectId;
                  if (projectId) selectProject(projectId);
                  setOrphanScope("current");
                  setOrphanMode("assets");
                  showDiscover("assets");
                  setOrphanAutoRunSeq((seq) => seq + 1);
                }}>Show files with no known links</button>
              </div>
            </section>
            ) : null}

            {resultView === "summary" ? <DecisionAssessmentCard planJobId={planJobStatus?.state === "completed" ? planJobStatus.jobId : null} fingerprint={operationPlan.targetFingerprint} onCheckOutdated={unlinkOutdatedBackup} /> : null}
            {resultView === "attention" ? (
            <section className="plan-step" data-help="Groups that show how closely to look before you clean up. None of them means safe to delete, and the colours are only a visual hint.">
              <div className="safe-manage-step">
                <div className="heading-with-help">
                  <h3>How closely to look</h3>
                  <ConceptHelp concept="safeManage" />
                </div>
              </div>
              {visibleRiskTiers.active.length ? (
                <div className="risk-tier-grid" aria-label="Totals per group">
                  {visibleRiskTiers.active.map((risk) => (
                    <div className={`risk-tier-card risk-${risk.tier}`} key={risk.tier} data-help={risk.guide?.detail ?? "Look at these files as part of the project."}>
                      <div>
                        <strong>{risk.guide?.label ?? risk.tier}</strong>
                        <span>{risk.guide?.summary ?? "Look with the project"}</span>
                      </div>
                      <div className="risk-tier-total">
                        <strong>{risk.count}</strong>
                        <small>{risk.count === 1 ? "item" : "items"} · {formatOptionalBytes(risk.physicalBytes)}</small>
                      </div>
                    </div>
                  ))}
                </div>
              ) : <p className="plan-clean-note"><span className="plan-clean-check" aria-hidden="true">✓</span>Nothing to flag in any group.</p>}
              {visibleRiskTiers.clearCount > 0 && visibleRiskTiers.active.length ? (
                <p className="safe-manage-clear-summary"><CheckCircle2 size={14} /> {visibleRiskTiers.clearCount} other group{visibleRiskTiers.clearCount === 1 ? " has" : "s have"} nothing to flag.</p>
              ) : null}
              <details className="risk-guide-details">
                <summary data-help="Explains each group and what puts a file in it.">What each group means</summary>
                <div className="risk-guide-list">
                  {SAFE_MANAGE_RISK_GUIDE.map((entry) => (
                    <p key={entry.tier}><strong>{entry.label}:</strong> {entry.detail}</p>
                  ))}
                </div>
              </details>
            </section>
            ) : null}

            {resultView === "attention" || resultView === "details" ? (
            <section className="plan-step" data-help="Why Code Hangar won't call this space simply free to take: shared files, files that would break, private or protected files and Git notes. Empty lists help, but only once the link check is done.">
              <div className="safe-manage-step">
                <div className="heading-with-help">
                  <h3>{resultView === "details" ? "Every path and reason" : "Things to look at"}</h3>
                  <ConceptHelp concept="references" />
                </div>
              </div>
              <div className="plan-attention-grid">
                <div>
                  <span><Term help={TERM_HELP.sharedFiles}>Shared files</Term></span>
                  <strong>{attentionCounts.shared}</strong>
                  <small>Not in the estimate</small>
                </div>
                <div>
                  <span><Term help={TERM_HELP.filesThatWouldBreak}>Files that would break</Term></span>
                  <strong>{attentionCounts.dependents}</strong>
                  <small>{operationPlan.danglingAfter.filter((item) => item.crossProject).length} in another project</small>
                </div>
                {attentionCounts.brokenLinks > 0 ? (
                  <div>
                    <span>{alreadyBrokenTitle(alreadyBroken)}</span>
                    <strong>{attentionCounts.brokenLinks}</strong>
                    <small>{alreadyBrokenAllMissing(alreadyBroken) ? "Cleaning up doesn't change them" : "Cleaning up doesn't break a link because of them"}</small>
                  </div>
                ) : null}
                <div>
                  <span><Term help={TERM_HELP.privateAndProtected}>Private or protected</Term></span>
                  <strong>{attentionCounts.sensitiveProtected}</strong>
                  <small>Not in the estimate</small>
                </div>
                <div>
                  <span><Term help={TERM_HELP.gitNotes}>Git notes</Term></span>
                  <strong>{attentionCounts.gitWarnings}</strong>
                  <small>From the project's Git folder</small>
                </div>
              </div>
              <p className="safe-manage-confidence" data-help="How sure Code Hangar is about each finding: Sure, Very likely, Maybe or Can't tell. It says nothing about whether something is safe to delete.">
                <strong>How sure these findings are</strong><span>{reviewConfidenceLabel(operationPlan.confidenceSummary)}</span>
              </p>
              {clearedAttentionLabels.length ? (
                <p className="safe-manage-clear-summary"><CheckCircle2 size={14} /> Nothing found in: {clearedAttentionLabels.join(", ")}.{linksComplete ? "" : " The link check is still running, so this may change."}</p>
              ) : null}
              {resultView === "details" ? (
                <>
                  <details className="risk-guide-details">
                    <summary data-help="Explains each group and what puts a file in it.">What each group means</summary>
                    <div className="risk-guide-list">
                      {SAFE_MANAGE_RISK_GUIDE.map((entry) => (
                        <p key={entry.tier}><strong>{entry.label}:</strong> {entry.detail}</p>
                      ))}
                    </div>
                  </details>
                  {attentionCounts.shared > 0 ? <PlanList title="Shared files" note="Another project, or a cache your whole PC uses, also uses these. They stay where they are and aren't counted as space you could free." empty="No shared files found." items={operationPlan.sharedAssets.map((asset) => ({ primary: asset.displayName, segments: [{ text: asset.referencedBy.map((ref) => ref.projectName).join(", ") || "used outside your projects", tone: "tag" as const }] }))} help="Shared files stay where they are and aren't counted as space you could free." /> : null}
                  {attentionCounts.dependents > 0 ? <PlanList title="Files that would break" note={wouldBreak.length === 1 ? `${dependentSentence(wouldBreak[0])}${wouldBreak[0].crossProject ? " That file is in another project." : ""}` : "Each file links to a file in this check (file → the file it links to). Removing that file would leave the link broken. ⚠ marks files in another project."} empty="No files would break, as far as Code Hangar knows." items={wouldBreak.map(formatDependentRow)} help="Files marked ⚠ are in another project and link here from outside this one." /> : null}
                  {attentionCounts.brokenLinks > 0 ? <PlanList title={alreadyBrokenTitle(alreadyBroken)} note={alreadyBrokenNote(alreadyBroken)} empty="No broken links found." items={alreadyBroken.map(formatDependentRow)} help={alreadyBrokenAllMissing(alreadyBroken) ? "These links were broken before the check. Fix them in the file if you like; deleting or moving files doesn't change them." : "Code Hangar found these before the check, inside the checked files. Fix them in the file if you like; deleting or moving files doesn't break a link because of them."} /> : null}
                  {operationPlan.danglingTruncated ? <p className="plan-value-note">…and more. Not all links are shown.</p> : null}
                  {attentionCounts.sensitiveProtected > 0 ? <PlanList title="Private or protected files" note="Their contents stay hidden. They aren't counted as space you could free, but a backup and move include them after a warning." empty="No private or protected files here." items={sensitiveProtectedItems.map((row) => ({ ...row, segments: row.segments?.map((segment) => ({ ...segment, text: protectionTagLabel(segment.text) })) }))} help="Code Hangar spots these by name and place, not by reading them, so it isn't a guarantee either way." /> : null}
                  {attentionCounts.gitWarnings > 0 ? <PlanList title="Git notes" note="Signs of Git work that may not be saved in a commit yet. Check them in Git before you clean up." empty="No Git notes." items={operationPlan.gitWarnings.map((item) => item.message)} help="Based only on the project's own Git folder on this PC. Code Hangar never changes Git." /> : null}
                  {advancedMode ? <p className="plan-value-note">Note from the check: {operationPlan.recommendedAction}</p> : null}
                </>
              ) : advancedPrompt && hasAttentionDetail ? (
                <div className="plan-detail-mode-prompt" data-help="Counts stay short here. Details lists every path, only for groups with findings.">
                  <span>{advancedPrompt.note}</span>
                  <button type="button" className="secondary-button slim" data-help="Opens the Details tab with every path and reason. It changes nothing else." onClick={showDetails}>
                    {advancedPrompt.buttonLabel}
                  </button>
                </div>
              ) : null}
            </section>
            ) : null}

            {/* Free up space right below already offers choose, back up and move. */}
            {resultView === "summary" && nextStep && !(mutationAvailable && (nextStep.action === "choose" || nextStep.action === "backup" || nextStep.action === "move")) ? (
            <section className="plan-step" data-help="What to do next, worked out from the counts above. Nothing on this page happens on its own.">
              <div className="safe-manage-step">
                <div className="heading-with-help">
                  <h3>What to do next</h3>
                  <ConceptHelp concept="nextStep" />
                </div>
              </div>
              <div className="plan-recommendation" data-help="A next step based on this check. It's not an instruction, and nothing happens unless you press a button.">
                <strong>{nextStep.title}</strong>
                <span>{nextStep.detail}</span>
                {nextStep.action === "attention" ? (
                  <button type="button" className="secondary-button slim" data-help="Opens Things to look at for this check. It changes nothing." onClick={() => setResultView("attention")}>Show things to look at</button>
                ) : nextStep.action === "recheck" ? (
                  <button type="button" className="secondary-button slim" disabled={calculateDisabled} data-help={calculateHelp} onClick={() => void buildPreviewPlan()}>Check again</button>
                ) : nextStep.action === "choose" ? (
                  <span className="button-row">
                    <button type="button" className="action-button slim" disabled={actions.deleteDisabled} data-help={actions.deleteHelp} onClick={onOpenDelete}>Delete…</button>
                    <button type="button" className="secondary-button slim" disabled={actions.backupDisabled} data-help={`The first step of moving to a recovery folder. ${actions.backupHelp}`} onClick={pressBackup}>Back up…</button>
                  </span>
                ) : nextStep.action === "backup" ? (
                  <button type="button" className="action-button slim" disabled={actions.backupDisabled} data-help={actions.backupHelp} onClick={pressBackup}>Back up…</button>
                ) : nextStep.action === "move" ? (
                  <button type="button" className="action-button slim" disabled={actions.moveDisabled} data-help={actions.moveHelp} onClick={pressMove}>Move to recovery folder…</button>
                ) : nextStep.action === "recovery" ? (
                  <button type="button" className="action-button slim" data-help="Opens Recovery, where you can restore the moved files or delete them permanently. Opening it changes nothing." onClick={showRecovery}>Open Recovery</button>
                ) : null}
              </div>
            </section>
            ) : null}
          </>
        ) : null}

        {/* Free up space — always visible, one step leads to the next. */}
        {mutationAvailable ? (
          <section className="plan-step safe-manage-actions free-space-steps" aria-labelledby="free-space-title" data-help={deleteOffered
            ? "Free up space in steps you confirm: delete the files, or back up and move them to a recovery folder. Nothing happens unless you press a button and confirm."
            : "Free up space in steps you confirm: back up, then move to a recovery folder. Nothing is deleted here; deleting permanently is a separate choice in Recovery."}>
            <div className="safe-manage-step">
              <div className="heading-with-help">
                <h3 id="free-space-title">{deleteOffered ? "Free up space: delete or move" : "Free up space: back up, then move"}</h3>
                <ConceptHelp concept={deleteOffered ? "freeSpace" : "backup"} />
              </div>
              <span className="safe-manage-status" role="status" aria-live="polite">{actions.nextStep}</span>
            </div>
            {deleteOffered && scope && !actions.deleteDisabled ? (
              <p className="free-space-ready">
                {scope.fileCount > 0
                  ? `Ready: ${plural(scope.fileCount, "file")} (${formatBytes(scope.fileBytes)}) can be deleted or moved.`
                  : "Ready: no file is listed yet. You can include the folders kept as one item when you delete."}
                {scope.retainedCount + scope.protectedFileCount > 0 ? ` ${plural(scope.retainedCount + scope.protectedFileCount, "item")} ${scope.retainedCount + scope.protectedFileCount === 1 ? "stays where it is" : "stay where they are"}.` : ""}
                {scope.protectedFileCount > 0 ? ` ${privateNeverDeletedLine(scope.protectedFileCount)}` : ""}
              </p>
            ) : null}
            {deleteOffered ? (
              <div className="free-space-card free-space-delete">
                <div className="free-space-card-head">
                  <div>
                    <strong>{temporaryLook ? "Delete from this folder" : "Delete from the project"}</strong>
                    <small>{temporaryLook
                      ? "Only after a backup that keeps a copy in Recovery, because this folder isn't in your projects. Private files stay unless you tick them; shared files always stay."
                      : "Choose how: with a backup, to the Recycle Bin, or permanently. Private files stay unless you tick them; shared files always stay."}</small>
                  </div>
                  <button type="button" className="action-button" disabled={actions.deleteDisabled} data-help={actions.deleteHelp} onClick={onOpenDelete}>
                    Delete…
                  </button>
                </div>
                {actions.deleteDisabled && !mutationBusy ? <small className="free-space-step-note">{actions.deleteHelp}</small> : null}
                {deleteOutcome && lastReviewDelete ? (
                  <div ref={deleteResultRef} className={`free-space-card review-delete-result ${deleteOutcome.tone}`} role="status" aria-live="polite">
                    {deleteOutcome.freedBytes > 0 ? (
                      <strong className="review-delete-freed">About <CountUp value={deleteOutcome.freedBytes} startFrom={0} format={formatBytes} announceFinal /> freed</strong>
                    ) : null}
                    <strong>{deleteOutcome.title}</strong>
                    {deleteOutcome.lines.map((line) => <span key={line}>{line}</span>)}
                    <div className="button-row">
                      {deleteOutcome.actions.includes("openBackupFolder") && deleteBackupId !== null && onOpenBackupFolder ? (
                        <button type="button" className="secondary-button slim" data-help="Opens the backup folder in File Explorer. Opening it changes nothing." onClick={() => onOpenBackupFolder(deleteBackupId)}>Open backup folder</button>
                      ) : null}
                      {deleteOutcome.actions.includes("openRecycleBin") && onOpenRecycleBin ? (
                        <button type="button" className="secondary-button slim" data-help="Opens the Windows Recycle Bin, where you can restore these files. Opening it changes nothing." onClick={onOpenRecycleBin}>Open Recycle Bin</button>
                      ) : null}
                      {deleteOutcome.actions.includes("removeFromCodeHangar") && onRemoveMissingProject ? (
                        <button type="button" className="secondary-button slim" data-help="Removes this project from Code Hangar's list. Its folder is already gone." onClick={onRemoveMissingProject}>Remove from Code Hangar</button>
                      ) : null}
                      {deleteOutcome.actions.includes("checkAgain") ? (
                        <button type="button" className="secondary-button slim" disabled={mutationBusy || planLoading} data-help="Checks this project again, so the numbers show what's still here. Checking changes nothing." onClick={() => void buildPreviewPlan()}>Check again</button>
                      ) : null}
                      {onDismissDeleteResult ? (
                        <button type="button" className="secondary-button slim" data-help="Hide this result. Nothing changes." onClick={onDismissDeleteResult}>Close</button>
                      ) : null}
                    </div>
                  </div>
                ) : null}
                {stepMessage("delete")}
              </div>
            ) : null}
            {deleteOffered ? (
              <div className="free-space-card-head free-space-move-head">
                <div>
                  <strong>Move to a recovery folder</strong>
                  <small>Takes the files out of the project into a folder you choose. You can restore them from Recovery.</small>
                </div>
              </div>
            ) : null}
            <ol className="free-space-step-list">
              <li className={`free-space-step ${actions.backupReady ? "done" : actions.backupDisabled ? "waiting" : "ready"}`}>
                <div className="free-space-step-head">
                  <span className="free-space-step-number" aria-hidden="true">{actions.backupReady ? "✓" : "1"}</span>
                  <div>
                    <strong>Back up</strong>
                    <small>{backupStatus}</small>
                  </div>
                  <button type="button" className={actions.backupReady ? "secondary-button" : "action-button"} disabled={actions.backupDisabled} data-help={actions.backupHelp} onClick={pressBackup}>
                    Back up…
                  </button>
                </div>
                <p>Code Hangar copies the files to a folder you choose and <Term help={TERM_HELP.checkedCopy}>checks every copy</Term>. Your originals stay where they are. You can stop after this step.</p>
                {protectedInScope > 0 ? (
                  <p className="free-space-step-note">This backup will include {plural(protectedInScope, "private or protected file")} (like passwords or keys). You'll see them listed before anything is copied.</p>
                ) : null}
                <details className="free-space-options">
                  <summary data-help="Optional settings for this backup: a name tag, and whether a folder on the same drive is allowed.">Backup options</summary>
                  <div className="backup-level-control" data-help="Only the name saved with the backup changes. Every choice copies and checks the same files.">
                    <span>Backup name tag (optional)</span>
                    <small>Only the name saved with the backup changes. Every choice copies and checks the same files.</small>
                    <div className="backup-level-options" role="group" aria-label="Backup name tag">
                      <button type="button" aria-pressed={mutationBackupLevel === "minimal"} className={mutationBackupLevel === "minimal" ? "active" : ""} data-help="Saves the name Minimal with the backup. It copies and checks the same files as the others." onClick={() => setMutationBackupLevel("minimal")}>
                        <strong>Minimal</strong>
                        <small>Name only</small>
                      </button>
                      <button type="button" aria-pressed={mutationBackupLevel === "standard"} className={mutationBackupLevel === "standard" ? "active" : ""} data-help="Saves the name Standard with the backup. This is the default, and it copies and checks the same files." onClick={() => setMutationBackupLevel("standard")}>
                        <strong>Standard</strong>
                        <small>Default name</small>
                      </button>
                      <button type="button" aria-pressed={mutationBackupLevel === "full"} className={mutationBackupLevel === "full" ? "active" : ""} data-help="Saves the name Full with the backup. It doesn't add any files beyond the others." onClick={() => setMutationBackupLevel("full")}>
                        <strong>Full</strong>
                        <small>Name only</small>
                      </button>
                    </div>
                  </div>
                  <label className="check-row" data-help="Normally refused: if that drive fails you lose both copies, and the backup uses the space you want to free. Turn this on only on purpose.">
                    <input type="checkbox" checked={mutationAllowSameVolume} onChange={(event) => setMutationAllowSameVolume(event.target.checked)} />
                    <span>Allow a backup folder on the same drive</span>
                  </label>
                </details>
                {stepMessage("backup")}
              </li>
              <li className={`free-space-step ${moveOutcome && !moveOutcome.stopped ? "done" : actions.moveDisabled ? "waiting" : "ready"}`}>
                <div className="free-space-step-head">
                  <span className="free-space-step-number" aria-hidden="true">{moveOutcome && !moveOutcome.stopped ? "✓" : "2"}</span>
                  <div>
                    <strong>Move to a recovery folder</strong>
                    <small>{moveStatus}</small>
                  </div>
                  <button type="button" className="secondary-button danger-outline" disabled={actions.moveDisabled} data-help={actions.moveHelp} onClick={pressMove}>
                    Move to recovery folder…
                  </button>
                </div>
                <p>Moving takes the files out of the project into a <Term help={TERM_HELP.recoveryFolder}>recovery folder</Term> you choose. Anything that can't be moved safely stays where it is. Moved files keep using space until you delete them permanently in Recovery; your backup is kept separately.</p>
                {moveOutcome ? (
                  <div ref={moveResultRef} className={`mutation-completion${moveOutcome.stopped ? " stopped" : ""}`} role="status" aria-live="polite">
                    {moveOutcome.stopped ? <AlertTriangle size={18} aria-hidden="true" /> : <CheckCircle2 size={18} aria-hidden="true" />}
                    <div>
                      <strong>{moveOutcome.title}</strong>
                      <span>{moveOutcome.detail}</span>
                    </div>
                    <button type="button" className="secondary-button compact" data-help="Opens Recovery, where you can restore these files or delete them permanently." onClick={showRecovery}>Open Recovery</button>
                  </div>
                ) : null}
                {stepMessage("move")}
              </li>
            </ol>
            <div className="free-space-footer">
              <span>Moved files earlier? Restore them or delete them permanently in Recovery. Restoring never overwrites a file that's already there.</span>
              <button type="button" className="secondary-button" data-help="Opens Recovery, where you can restore moved files or delete them permanently. Opening it changes nothing." onClick={showRecovery}>
                Open Recovery
              </button>
            </div>
            {mutationProgress && mutationProgress.phase !== "backup" && mutationProgress.phase !== "move" && !(deleteOffered && (mutationProgress.phase === "delete" || mutationProgress.phase === "recycle")) ? <MutationProgressPanel progress={mutationProgress} onCancel={cancelMutation} /> : null}
            {visibleMessage && messageStep === null ? <p className="mutation-message" role="status" aria-live="polite" data-help="The result of your last backup or move.">{visibleMessage}</p> : null}
          </section>
        ) : null}
        {!mutationAvailable && mutationMessage ? <p className="mutation-message" role="status" aria-live="polite" data-help="The result of your last backup or move.">{mutationMessage}</p> : null}
      </div>
    </section>
  );
}

export function safeManageAdvancedPrompt(advancedMode: boolean) {
  if (advancedMode) return null;
  return {
    buttonLabel: "Show every path and reason",
    note: "Counts stay short here. Details lists every path, only for groups with findings."
  };
}

export function reviewConfidenceLabel(summary: OperationPlan["confidenceSummary"]) {
  const levels = [`${summary.high} sure`, `${summary.medium} very likely`, `${summary.low} maybe`];
  if (summary.unknown > 0) levels.push(`${summary.unknown} can't tell`);
  return levels.join(" · ");
}

/**
 * Merge display-only protection signals by path. The operation plan keeps its
 * original sensitive/protected arrays for all gate and accounting decisions; this
 * removes duplicate visual rows when one file matches more than one policy.
 * Tags keep the raw codes; the view maps them to words with protectionTagLabel.
 */
export function sensitiveProtectedRows(
  sensitiveFiles: OperationPlan["sensitiveFiles"],
  protectedHits: OperationPlan["protectedHits"]
): PlanRow[] {
  const rows = new Map<string, PlanRow>();
  const addTag = (path: string, text: string) => {
    const key = path.replaceAll("\\", "/").toLocaleLowerCase();
    const row = rows.get(key) ?? { primary: path, segments: [] };
    const segments = row.segments ?? [];
    if (!segments.some((segment) => segment.text.toLocaleLowerCase() === text.toLocaleLowerCase())) {
      segments.push({ text, tone: "tag" });
    }
    row.segments = segments;
    rows.set(key, row);
  };
  for (const item of sensitiveFiles) addTag(item.path, "sensitive");
  for (const item of protectedHits) addTag(item.path, item.level);
  return [...rows.values()];
}
