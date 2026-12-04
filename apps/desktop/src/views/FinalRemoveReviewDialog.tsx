import { useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent, ReactNode } from "react";
import { AlertTriangle, Archive, CheckCircle2, ShieldCheck, XCircle } from "lucide-react";
import { DIALOG_FOCUSABLE_SELECTOR, DIALOG_INITIAL_FOCUS_SELECTOR, nextDialogFocusIndex } from "../dialogFocus";
import type {
  FinalRemoveBatchPreview,
  FinalRemoveBatchProgress,
  FinalRemoveBatchResult,
  FinalRemoveObjectDecision,
  FinalRemoveProjectPreview,
  FinalRemoveReasonCode,
  FinalRemoveScope,
  FinalRemoveVolumeImpact
} from "../types";
import { displayLocalPath, formatBytes } from "../ui";
import { presentBackendMessage, type BackendMessage } from "../backendMessage";
import { BackendMessageDetails } from "../BackendMessageDetails";
import { DialogCloseContext } from "./dialogCloseContext";

export interface FinalRemoveReviewSelection {
  projects: FinalRemoveProjectPreview[];
  objects: FinalRemoveObjectDecision[];
  objectsToDelete: FinalRemoveObjectDecision[];
  selectedTopologyGroupIds: string[];
  readyObjects: number;
  needsArchiveV2Objects: number;
  blockedObjects: number;
  blockedSubtrees: number;
  volumeLabels: string[];
  deleteObjects: number;
  capacityBlockedObjects: number;
  capacityLimit: number | null;
  capacityExceeded: boolean;
  capacityOverflow: number;
}

function isExplicitlyEligible(object: FinalRemoveObjectDecision): boolean {
  return object.eligibility === "ready" || object.eligibility === "needsArchiveV2";
}

/** "1 item" / "3 items": permanent delete counts files and folders alike. */
export function finalRemoveItemCount(count: number): string {
  return `${count} item${count === 1 ? "" : "s"}`;
}

const REVIEW_PAGE_SIZE = 100;

/** Bound each review or result list while keeping every entry reachable. */
export function finalRemovePage<T>(items: readonly T[], requestedPage: number) {
  const pageCount = Math.max(1, Math.ceil(items.length / REVIEW_PAGE_SIZE));
  const page = Math.min(Math.max(0, Math.trunc(requestedPage) || 0), pageCount - 1);
  const first = page * REVIEW_PAGE_SIZE;
  return { total: items.length, page, pageCount, first, items: items.slice(first, first + REVIEW_PAGE_SIZE) };
}

/** Keep every eligible copy inspectable without rendering a huge batch at once. */
export function finalRemoveVisibleCopies(
  objects: FinalRemoveObjectDecision[],
  projects: FinalRemoveProjectPreview[],
  query: string,
  requestedPage: number
) {
  const projectNames = new Map(projects.map((project) => [project.groupId, `${project.projectName} ${project.originalRoot}`]));
  const needle = query.trim().toLocaleLowerCase();
  const matches = needle
    ? objects.filter((object) => `${projectNames.get(object.groupId) ?? ""} ${object.relativePath}`.toLocaleLowerCase().includes(needle))
    : objects;
  const visible = finalRemovePage(matches, requestedPage);
  return { matches: visible.total, page: visible.page, pageCount: visible.pageCount, first: visible.first, objects: visible.items };
}

export function finalRemovePreviewIsExpired(expiresAt: string, now = Date.now()): boolean {
  const expiry = Date.parse(expiresAt);
  return !Number.isFinite(expiry) || expiry <= now;
}

export function finalRemoveReviewSelection(
  preview: FinalRemoveBatchPreview,
  scope: FinalRemoveScope,
  onlyEntryIds?: readonly number[]
): FinalRemoveReviewSelection {
  // Only these items (AI apps' permanent deletes), each with everything that must go with it.
  const onlyTopologyIds = onlyEntryIds
    ? new Set(preview.objects
      .filter((object) => onlyEntryIds.includes(object.entryId))
      .map((object) => object.topologyGroupId))
    : null;
  const selectedGroupIds = scope.kind === "project"
    ? new Set([scope.groupId])
    : scope.kind === "groups"
      ? new Set(scope.groupIds)
      : new Set(preview.projects.map((project) => project.groupId));
  const projects = preview.projects.filter((project) => selectedGroupIds.has(project.groupId));
  const objects = preview.objects.filter((object) => (
    selectedGroupIds.has(object.groupId)
    && object.lifecycle === "held"
    && (onlyTopologyIds === null || onlyTopologyIds.has(object.topologyGroupId))
  ));
  const eligibleTopologyIds = new Set(preview.eligibleTopologyGroupIds);
  const heldMembersByTopology = new Map<string, FinalRemoveObjectDecision[]>();
  for (const object of preview.objects) {
    if (object.lifecycle !== "held") continue;
    const members = heldMembersByTopology.get(object.topologyGroupId) ?? [];
    members.push(object);
    heldMembersByTopology.set(object.topologyGroupId, members);
  }
  const candidateTopologyIds = new Set(objects
    .filter(isExplicitlyEligible)
    .map((object) => object.topologyGroupId));
  const selectedTopologyGroupIds = Array.from(candidateTopologyIds).filter((topologyGroupId) => {
    if (!eligibleTopologyIds.has(topologyGroupId)) return false;
    const heldMembers = heldMembersByTopology.get(topologyGroupId) ?? [];
    return heldMembers.length > 0
      && heldMembers.every((object) => selectedGroupIds.has(object.groupId) && isExplicitlyEligible(object));
  });
  const selectedTopologyIds = new Set(selectedTopologyGroupIds);
  const selectedObjects = objects.filter((object) => (
    isExplicitlyEligible(object) && selectedTopologyIds.has(object.topologyGroupId)
  ));
  const volumeLabels = Array.from(new Set(objects
    .filter((object) => isExplicitlyEligible(object) && selectedTopologyIds.has(object.topologyGroupId))
    .map((object) => object.heldVolumeLabel)));
  const capacityLimit = Number.isSafeInteger(preview.maxDeleteObjects) && preview.maxDeleteObjects >= 0
    ? preview.maxDeleteObjects
    : null;
  const capacityBlockedObjects = objects.filter((object) => (
    object.eligibility === "blocked" && object.reasonCode === "capacityBlocked"
  )).length;
  const capacityOverflow = capacityLimit === null
    ? selectedObjects.length + capacityBlockedObjects
    : Math.max(0, selectedObjects.length - capacityLimit, capacityBlockedObjects);
  const capacityExceeded = capacityLimit === null || capacityOverflow > 0;
  return {
    projects,
    objects,
    objectsToDelete: selectedObjects,
    selectedTopologyGroupIds,
    readyObjects: selectedObjects.filter((object) => object.eligibility === "ready").length,
    needsArchiveV2Objects: selectedObjects.filter((object) => object.eligibility === "needsArchiveV2").length,
    blockedObjects: objects.length - selectedObjects.length,
    blockedSubtrees: projects.reduce((total, project) => total + project.blockedSubtrees.length, 0),
    volumeLabels,
    deleteObjects: selectedObjects.length,
    capacityBlockedObjects,
    capacityLimit,
    capacityExceeded,
    capacityOverflow
  };
}

/** Plain words for each backend reason code. The raw backend text stays under Technical details. */
export function finalRemoveReasonLabel(reason: FinalRemoveReasonCode): string {
  switch (reason) {
    case "archiveVerified": return "Safety archive checked";
    case "legacyContentOnly": return "Needs a safety archive first: the older copy doesn't keep every Windows file detail";
    case "archiveMissing": return "The safety archive is missing";
    case "archiveCorrupt": return "The safety archive failed its check";
    case "unsupportedReparse": return "This is a Windows link (junction or symlink), which Code Hangar can't delete safely";
    case "unsupportedEfs": return "This file is encrypted by Windows (EFS), which Code Hangar can't archive";
    case "unsupportedObjectStream": return "This file has hidden extra data that Code Hangar can't archive";
    case "externalHardlink": return "This file shares its data with a file outside this delete (a hard link)";
    case "nonNtfs": return "This drive isn't NTFS, so Code Hangar can't prove a safe delete";
    case "cloudOrRecall": return "Online-only file (not downloaded): checking it would download it";
    case "locked": return "In use by another program";
    case "identityChanged": return "The file changed after the check";
    case "insufficientSpace": return "Not enough free space to make the safety archive";
    case "permissionDenied": return "Windows denied access to this file";
    // These three are real install problems (release check file missing or damaged,
    // helper bytes changed), never "Windows doesn't know the publisher": a self-signed
    // build is accepted when its owner-signed release manifest and hashes match.
    case "helperUnsigned": return "Code Hangar's release check file is missing or damaged";
    case "helperUntrusted": return "Code Hangar couldn't confirm its permission helper is this version's own";
    case "releaseManifestMismatch": return "Code Hangar's permission helper doesn't match this version";
    case "uacCancelled": return "Windows permission was cancelled, so nothing was deleted";
    case "capacityBlocked": return "Over the limit for one permanent delete";
    case "scratchCleanupPending": return "Temporary check files still need to be cleaned up";
    case "stopRequested": return "Kept because you pressed Stop";
    case "archiveFailed": return "Code Hangar couldn't make or check the safety archive, so this item wasn't deleted";
    case "helperFailed": return "Code Hangar's permission helper stopped before it finished, so this item wasn't deleted";
    // The run stopped before this item: it was never claimed for deletion.
    case "notReached": return "Not deleted: Code Hangar stopped before it got to this item. The file wasn't touched";
    // The helper answered this item, then Code Hangar's own step for it failed.
    case "answeredNotFinished": return "Not deleted: Code Hangar got to this item but couldn't finish with it. The file wasn't touched";
    case "descendantKept": return "Something inside this folder stayed, so the folder stays too";
    case "interrupted": return "The delete stopped before Code Hangar could confirm what happened to this item";
  }
}

/** What the person can do about each reason, worked out here rather than taken from backend text. */
export function finalRemoveReasonNextStep(reason: FinalRemoveReasonCode): string {
  switch (reason) {
    case "archiveVerified": return "It can be deleted.";
    case "legacyContentOnly": return "Windows will ask for permission so Code Hangar can make one.";
    case "locked": return "Close the program that uses it, then press Refresh in Recovery.";
    case "identityChanged":
    case "scratchCleanupPending":
    case "archiveFailed":
    case "helperFailed":
    case "notReached":
    case "answeredNotFinished":
    case "interrupted": return "Press Refresh in Recovery, then try again.";
    case "descendantKept": return "Sort out what's inside it, then press Refresh in Recovery.";
    case "insufficientSpace": return "Free up space on that drive, then press Refresh in Recovery.";
    case "uacCancelled": return "Try again, and allow it when Windows asks.";
    case "capacityBlocked": return "Delete one project at a time.";
    case "helperUnsigned":
    case "helperUntrusted":
    case "releaseManifestMismatch": return "Reinstall Code Hangar, then try again.";
    default: return "It stays in the recovery folder.";
  }
}

/** One source for the progress step names, used here and on the Recovery page. */
export function finalRemovePhaseLabel(phase: FinalRemoveBatchProgress["phase"]): string {
  switch (phase) {
    case "waitingForUac": return "Waiting for Windows permission";
    case "verifyingArchives": return "Checking the safety archives";
    case "roundtrip": return "Testing that the safety archives can be read back";
    case "parentDisposition": return "Updating the folders that hold these items";
    case "deleting": return "Deleting items";
    case "cleaningDirs": return "Removing empty folders";
    case "stoppingAfterCurrentTopologyGroup": return "Stopping after the current group of files";
    case "finished": return "Finished, checking the result";
    case "interrupted": return "Interrupted, checking what was done";
  }
}

export function finalRemoveQualityLabel(quality: FinalRemoveVolumeImpact["quality"]): string {
  switch (quality) {
    case "exactObjectAllocation": return "Measured space used on disk";
    case "estimated": return "An estimate, not a promise";
    case "observedNoisy": return "Measured change in free space; other programs affect it too";
  }
}

export function finalRemoveMeasurementLabel(impact: FinalRemoveVolumeImpact): string {
  return finalRemoveQualityLabel(impact.quality);
}

export function finalRemoveResultStatusLabel(status: FinalRemoveBatchResult["status"]): string {
  switch (status) {
    case "completed": return "finished";
    case "partial": return "partly done";
    case "cancelled": return "stopped";
    case "failed": return "failed";
    case "interrupted": return "interrupted";
  }
}

export function finalRemoveResultSummary(result: FinalRemoveBatchResult): string {
  const kept = result.keptObjects + result.failedObjects;
  const deleted = `${finalRemoveItemCount(result.deletedObjects)} ${result.deletedObjects === 1 ? "was" : "were"} deleted`;
  if (result.status === "completed") {
    return `${deleted} from the recovery folder for good. Safety archives were kept.`;
  }
  if (result.status === "cancelled") {
    return `You stopped the delete after ${deleted}. ${finalRemoveItemCount(kept)} you selected ${kept === 1 ? "is" : "are"} still in the recovery folder, and safety archives were kept.`;
  }
  if (result.deletedObjects === 0 && result.failedObjects === 0) {
    return `Nothing was deleted. ${kept === 1 ? "The item is" : `All ${finalRemoveItemCount(kept)} are`} still in the recovery folder; the reason is listed below. Your backup and safety archives were kept.`;
  }
  return `${deleted}; ${finalRemoveItemCount(kept)} ${kept === 1 ? "is" : "are"} still in the recovery folder or ${kept === 1 ? "needs" : "need"} a look. Safety archives were kept.`;
}

function finalRemoveItemStateLabel(state: FinalRemoveBatchResult["items"][number]["state"]): string {
  switch (state) {
    case "planned": return "Planned, not deleted";
    case "archiveFinalizing": return "Safety archive not confirmed yet";
    case "archiveVerified": return "Safety archive checked; still in the recovery folder";
    case "blocked": return "Must stay";
    case "deleteIntent": return "Delete was started; checking whether it finished";
    case "deleteFailed": return "Couldn't delete it; still in the recovery folder";
    case "kept": return "Kept in the recovery folder";
    case "deleted": return "Deleted";
    case "reconciledDeleted": return "Deleted (confirmed from past actions)";
  }
}

function useFinalRemoveDialogFocus(onCancel: () => void, canCancel: boolean) {
  const dialogRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const previouslyFocused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const initial = dialogRef.current?.querySelector<HTMLElement>(DIALOG_INITIAL_FOCUS_SELECTOR);
    initial?.focus({ preventScroll: true });
    return () => previouslyFocused?.focus({ preventScroll: true });
  }, []);
  const onDialogKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape" && canCancel) {
      event.preventDefault();
      onCancel();
      return;
    }
    if (event.key !== "Tab") return;
    const focusable = Array.from(dialogRef.current?.querySelectorAll<HTMLElement>(DIALOG_FOCUSABLE_SELECTOR) ?? []);
    const currentIndex = focusable.indexOf(document.activeElement as HTMLElement);
    const nextIndex = nextDialogFocusIndex(focusable.length, currentIndex, event.shiftKey);
    event.preventDefault();
    if (nextIndex < 0) {
      dialogRef.current?.focus();
      return;
    }
    focusable[nextIndex]?.focus();
  };
  return { dialogRef, onDialogKeyDown };
}

function selectedVolumes(preview: FinalRemoveBatchPreview, selection: FinalRemoveReviewSelection) {
  const selectedTopologyIds = new Set(selection.selectedTopologyGroupIds);
  if (selectedTopologyIds.size === 0) {
    return preview.volumes.map((volume) => ({ ...volume, projectedReleaseBytes: 0 }));
  }
  const volumeIds = new Set(selection.objects
    .filter((object) => isExplicitlyEligible(object) && selectedTopologyIds.has(object.topologyGroupId))
    .map((object) => object.heldVolumeId));
  return preview.volumes.filter((volume) => volumeIds.has(volume.volumeId));
}

function blockedReasonSummaries(selection: FinalRemoveReviewSelection) {
  const summaries = new Map<FinalRemoveReasonCode, { count: number; detail: string }>();
  for (const object of selection.objects) {
    if (isExplicitlyEligible(object)) continue;
    const current = summaries.get(object.reasonCode);
    summaries.set(object.reasonCode, {
      count: (current?.count ?? 0) + 1,
      detail: current?.detail ?? object.remediation ?? object.reason
    });
  }
  return Array.from(summaries, ([reasonCode, value]) => ({ reasonCode, ...value }));
}

/**
 * Plain words for backend text kept with an earlier result: a Past actions
 * row, a file Restore all couldn't put back, a permanent-delete item. These
 * rows don't name what was being tried, so the plain reason leads (a Windows
 * error code reads as words) and the exact text stays under Technical details.
 */
export function recordedBackendMessage(raw: string): BackendMessage {
  const message = presentBackendMessage(raw);
  const reason = message.reason.trim();
  if (message.code !== "unknown" || reason.length === 0) return message;
  const lead = `${reason[0].toUpperCase()}${reason.slice(1)}`;
  return { ...message, headline: /[.!?…]$/.test(lead) ? lead : `${lead}.` };
}

function TechnicalDetails({ text }: { text: string }) {
  return (
    <details className="final-remove-technical">
      <summary data-help="Shows Code Hangar's own wording for this item, for support. It changes nothing.">Technical details</summary>
      <span>{text}</span>
    </details>
  );
}

function VolumeImpactTable({ volumes, result = false }: { volumes: FinalRemoveVolumeImpact[]; result?: boolean }) {
  if (volumes.length === 0) {
    return <p className="muted final-remove-no-volume">No drive details for this list.</p>;
  }
  return (
    <div className="final-remove-volume-scroll">
      <table className="final-remove-volume-table">
        <caption>{result ? "What changed on each drive" : "What this would change on each drive"}</caption>
        <thead>
          <tr>
            <th scope="col">Drive</th>
            <th scope="col">Freed when moved</th>
            <th scope="col">{result ? "In the recovery folder before" : "In the recovery folder now"}</th>
            <th scope="col">{result ? "Freed from the recovery folder" : "Would be freed"}</th>
            <th scope="col">Kept in safety archives (still uses space)</th>
            {result ? <th scope="col">Free space changed by</th> : null}
          </tr>
        </thead>
        <tbody>
          {volumes.map((volume) => (
            <tr key={volume.volumeId}>
              <th scope="row">{volume.label}<small>{finalRemoveMeasurementLabel(volume)}</small></th>
              <td>{formatBytes(volume.alreadyFreedFromSourceBytes)}</td>
              <td>{formatBytes(volume.heldAllocatedBytes)}</td>
              <td>{formatBytes(volume.projectedReleaseBytes)}</td>
              <td>{formatBytes(volume.archiveRetainedAllocatedBytes)}</td>
              {result ? <td>{volume.observedDeltaBytes == null ? "Not measured" : formatSignedBytes(volume.observedDeltaBytes)}</td> : null}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function formatSignedBytes(value: number): string {
  if (!Number.isFinite(value)) return "Not known yet";
  if (value === 0) return "0 B";
  return `${value > 0 ? "+" : "−"}${formatBytes(Math.abs(value))}`;
}

export function FinalRemoveReviewDialog({
  preview,
  scope,
  busy,
  canStop = true,
  progress,
  result,
  error,
  onCancel,
  onConfirm,
  onStop,
  secondOpinion,
  onlyEntryIds,
  now = Date.now
}: {
  preview: FinalRemoveBatchPreview;
  scope: FinalRemoveScope;
  busy: boolean;
  canStop?: boolean;
  progress: FinalRemoveBatchProgress | null;
  result: FinalRemoveBatchResult | null;
  error: string | null;
  onCancel: () => void;
  onConfirm: (selectedTopologyGroupIds: string[]) => void | Promise<void>;
  onStop: () => void | Promise<void>;
  /** Only these recovery-folder items (the permanent deletes AI apps asked for). */
  onlyEntryIds?: readonly number[];
  /**
   * Optional advice shown above the acknowledgement while there is something to
   * delete (AI Connector only; the Local edition never passes it). It only
   * advises: the tick, the delete button and what gets deleted never depend on it. A
   * function gets the projects (groups) selected now.
   */
  secondOpinion?: ReactNode | ((selection: { groupIds: string[] }) => ReactNode);
  /** Clock injection keeps expiry checks deterministic in tests. */
  now?: () => number;
}) {
  const [acknowledged, setAcknowledged] = useState(false);
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const [projectPage, setProjectPage] = useState(0);
  const [resultProjectPage, setResultProjectPage] = useState(0);
  const [previewExpired, setPreviewExpired] = useState(() => finalRemovePreviewIsExpired(preview.expiresAt, now()));
  const stopButtonRef = useRef<HTMLButtonElement>(null);
  const resultRef = useRef<HTMLDivElement>(null);
  const selection = useMemo(() => finalRemoveReviewSelection(preview, scope, onlyEntryIds), [preview, scope, onlyEntryIds]);
  const volumes = useMemo(() => selectedVolumes(preview, selection), [preview, selection]);
  const blockedReasons = useMemo(() => blockedReasonSummaries(selection), [selection]);
  const visibleCopies = useMemo(
    () => finalRemoveVisibleCopies(selection.objectsToDelete, selection.projects, query, page),
    [selection, query, page]
  );
  const selectedCountByProject = useMemo(() => {
    const counts = new Map<string, number>();
    for (const object of selection.objectsToDelete) counts.set(object.groupId, (counts.get(object.groupId) ?? 0) + 1);
    return counts;
  }, [selection]);
  const selectedProjects = useMemo(
    () => selection.projects.filter((project) => (selectedCountByProject.get(project.groupId) ?? 0) > 0),
    [selection.projects, selectedCountByProject]
  );
  const visibleProjects = finalRemovePage(selectedProjects, projectPage);
  const visibleResultProjects = finalRemovePage(result?.projects ?? [], resultProjectPage);
  const previewObjectsByEntryId = useMemo(
    () => new Map(preview.objects.map((object) => [object.entryId, object])),
    [preview.objects]
  );
  const previewProjectsByGroupId = useMemo(
    () => new Map(preview.projects.map((project) => [project.groupId, project])),
    [preview.projects]
  );
  const deleteCount = selection.deleteObjects;
  const outdatedErrorCode = error ? presentBackendMessage(error).code : null;
  const reviewNeedsRecheck = previewExpired
    || outdatedErrorCode === "permanentDeleteConfirmationExpired"
    || outdatedErrorCode === "permanentDeleteCheckOutdated";
  useEffect(() => {
    setPreviewExpired(finalRemovePreviewIsExpired(preview.expiresAt, now()));
    const remaining = Date.parse(preview.expiresAt) - now();
    if (!Number.isFinite(remaining) || remaining <= 0 || remaining > 2_147_483_647) return;
    const timer = window.setTimeout(() => setPreviewExpired(true), remaining);
    return () => window.clearTimeout(timer);
  }, [preview.previewId, preview.expiresAt, now]);
  useEffect(() => {
    if (reviewNeedsRecheck) setAcknowledged(false);
  }, [reviewNeedsRecheck]);
  useEffect(() => {
    setPage(0);
  }, [query, preview.previewId, scope]);
  useEffect(() => {
    setProjectPage(0);
  }, [preview.previewId, scope]);
  useEffect(() => {
    setResultProjectPage(0);
  }, [result?.batchId]);
  const slotContent = typeof secondOpinion === "function"
    ? secondOpinion({ groupIds: selection.projects.map((project) => project.groupId) })
    : secondOpinion;
  const selectionLabel = selection.projects.length === 1
    ? selection.projects[0]?.projectName ?? "this project"
    : `${selection.projects.length} projects`;
  const volumeLabel = selection.volumeLabels.length > 0 ? selection.volumeLabels.join(" and ") : "the listed drives";
  const deletionStarted = progress?.phase === "parentDisposition"
    || progress?.phase === "deleting"
    || progress?.phase === "cleaningDirs"
    || progress?.phase === "finished";
  const stopPending = progress?.phase === "stoppingAfterCurrentTopologyGroup";
  const executionUnknown = progress?.phase === "interrupted" || progress?.phase === "finished";
  const canCancel = !busy || result !== null || executionUnknown;
  const { dialogRef, onDialogKeyDown } = useFinalRemoveDialogFocus(onCancel, canCancel);
  // Second opinion's "Close this and set up…" closes only when Cancel could (dialogCloseContext).
  const closeFromSlot = () => { if (!canCancel) return false; onCancel(); return true; };
  const stopLabel = !canStop
    ? "Starting…"
    : stopPending
    ? "Stop requested…"
    : executionUnknown
    ? "Check and stop this delete"
    : deletionStarted
      ? "Stop after the current group of files"
      : "Cancel the safety archive step";
  const stopHelp = !canStop
    ? "Stop becomes available as soon as the permanent delete has started."
    : executionUnknown
    ? "Asks Code Hangar to check how this permanent delete ended and stop it if it's still running."
    : deletionStarted
      ? "Finishes the files being deleted now, because they must go together, then stops. Everything else stays."
      : "Stops before anything is deleted. Items stay in the recovery folder.";
  useEffect(() => {
    if (result) {
      resultRef.current?.focus();
    } else if (busy) {
      if (canStop && !stopPending) {
        stopButtonRef.current?.focus();
      } else {
        dialogRef.current?.focus();
      }
    }
  }, [busy, canStop, dialogRef, result, stopPending]);

  return (
    <div className="dialog-backdrop final-remove-backdrop" role="presentation" onMouseDown={() => { if (canCancel) onCancel(); }}>
      <div
        ref={dialogRef}
        className="command-dialog final-remove-review-dialog"
        role="dialog"
        tabIndex={-1}
        aria-modal="true"
        aria-labelledby="final-remove-review-title"
        aria-describedby="final-remove-review-description"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onDialogKeyDown}
      >
        <header className="dialog-header final-remove-dialog-header">
          <div>
            <h2 id="final-remove-review-title">
              {result
                ? "Permanent delete: what happened"
                : deleteCount > 0
                  ? `Delete permanently: ${finalRemoveItemCount(deleteCount)} from ${selectionLabel}?`
                  : `Delete permanently: ${selectionLabel}`}
            </h2>
            <p id="final-remove-review-description">
              {result
                ? "Here's what was deleted and what's still in the recovery folder. Safety archives weren't deleted."
                : "Only the copies in the reviewed list below are deleted, never your project. Use its search and pages to inspect every copy. This can't be undone in Code Hangar. Safety archives and your backup are kept."}
            </p>
          </div>
          {canCancel ? (
            <button
              data-dialog-initial-focus
              type="button"
              className="icon-button"
              onClick={onCancel}
              data-help={result ? "Close this result." : executionUnknown ? "Close this window. Permanent delete stays paused until Code Hangar knows how this one ended." : "Close without deleting anything."}
              aria-label={result ? "Close the result" : executionUnknown ? "Close; permanent delete stays paused until Code Hangar knows how it ended" : "Cancel permanent delete"}
            >
              <XCircle size={17} />
            </button>
          ) : null}
        </header>

        {result ? (
          <div ref={resultRef} className={`final-remove-result ${result.status}`} role="status" aria-live="polite" tabIndex={-1}>
            <div className="final-remove-result-heading">
              {result.status === "completed" ? <CheckCircle2 size={20} /> : <AlertTriangle size={20} />}
              <div>
                <strong>{result.status === "completed" ? "Permanent delete finished" : result.status === "partial" ? "Permanent delete partly done" : "Permanent delete needs a look"}</strong>
                <p>{finalRemoveResultSummary(result)}</p>
              </div>
            </div>
            <div className="final-remove-count-grid" aria-label="What happened, in numbers">
              <span><strong>{result.deletedObjects}</strong> deleted</span>
              <span><strong>{result.keptObjects}</strong> kept</span>
              <span><strong>{result.failedObjects}</strong> failed</span>
            </div>
            <VolumeImpactTable volumes={result.volumes} result />
            {result.projects.length > 0 ? (
              <section className="final-remove-project-results" aria-labelledby="final-remove-project-results-heading">
                <h3 id="final-remove-project-results-heading">Result by project</h3>
                <p>Showing {visibleResultProjects.first + 1}–{visibleResultProjects.first + visibleResultProjects.items.length} of {visibleResultProjects.total} projects.</p>
                <ul>
                  {visibleResultProjects.items.map((project) => {
                    const previewProject = previewProjectsByGroupId.get(project.groupId);
                    const originalRoot = project.originalRoot || previewProject?.originalRoot;
                    return (
                      <li key={project.groupId}>
                        <strong>{previewProject?.projectName ?? `Unnamed project (${project.groupId})`}</strong>
                        {originalRoot ? <span>{displayLocalPath(originalRoot)}</span> : null}
                        <small>{project.deleted} deleted · {project.kept} kept · {project.failed} failed</small>
                        {project.residualExists
                          ? <small>{project.residualEmpty ? "The folder they came from is still there, and it's empty." : "The folder they came from is still there, with files in it."}</small>
                          : originalRoot
                            ? <small>The folder they came from is no longer there.</small>
                            : null}
                      </li>
                    );
                  })}
                </ul>
                {visibleResultProjects.pageCount > 1 ? (
                  <nav aria-label="Result project pages">
                    <button type="button" className="secondary-button" disabled={visibleResultProjects.page === 0} data-help="Shows the previous page of project results." onClick={() => setResultProjectPage(visibleResultProjects.page - 1)}>Previous project results</button>
                    <span> Page {visibleResultProjects.page + 1} of {visibleResultProjects.pageCount} </span>
                    <button type="button" className="secondary-button" disabled={visibleResultProjects.page + 1 === visibleResultProjects.pageCount} data-help="Shows the next page of project results." onClick={() => setResultProjectPage(visibleResultProjects.page + 1)}>Next project results</button>
                  </nav>
                ) : null}
              </section>
            ) : null}
            {result.items.some((item) => item.state !== "deleted" && item.state !== "reconciledDeleted") ? (
              <section className="final-remove-exceptions" aria-labelledby="final-remove-result-exceptions">
                <h3 id="final-remove-result-exceptions">Items still in the recovery folder or needing a look</h3>
                <ul>
                  {result.items.filter((item) => item.state !== "deleted" && item.state !== "reconciledDeleted").map((item) => {
                    const object = previewObjectsByEntryId.get(item.entryId);
                    const project = object ? previewProjectsByGroupId.get(object.groupId) : undefined;
                    return (
                      <li key={item.entryId}>
                        <strong>
                          {object
                            ? `${project?.projectName ?? object.groupId}: ${displayLocalPath(object.relativePath)}`
                            : `Item #${item.entryId} (name not available)`}
                        </strong>
                        <span>
                          {finalRemoveItemStateLabel(item.state)}
                          {item.reasonCode ? `: ${finalRemoveReasonLabel(item.reasonCode)}` : ""}
                        </span>
                        {item.error
                          ? item.reasonCode
                            ? <TechnicalDetails text={item.error} />
                            : <BackendMessageDetails className="final-remove-item-error" message={recordedBackendMessage(item.error)} />
                          : null}
                      </li>
                    );
                  })}
                </ul>
              </section>
            ) : null}
            <div className="confirm-action-actions final-remove-dialog-actions">
              <button type="button" className="primary-button" onClick={onCancel} data-help="Close this result. Recovery shows what's left in the recovery folder.">Close</button>
            </div>
          </div>
        ) : (
          <>
            <div className="final-remove-count-grid" aria-label="What can be deleted">
              <span className="ready"><ShieldCheck size={16} /><strong>{selection.readyObjects}</strong> can be deleted now</span>
              <span className="needs"><Archive size={16} /><strong>{selection.needsArchiveV2Objects}</strong> need a safety archive first</span>
              <span className="blocked"><AlertTriangle size={16} /><strong>{selection.blockedObjects}</strong> must stay</span>
            </div>

            <div className="final-remove-archive-note">
              <Archive size={18} aria-hidden="true" />
              <div>
                <strong>Safety archives are kept</strong>
                <p>Before deleting, Code Hangar keeps a tested safety archive of each item. It keeps using space, and Code Hangar has no way to restore from it.</p>
              </div>
            </div>

            {selection.capacityBlockedObjects > 0 ? (
              <p className="final-remove-uac-note"><AlertTriangle size={17} /> This list has too many items, so nothing can be deleted from it and Windows won&apos;t ask for permission. The limit is below.</p>
            ) : deleteCount === 0 ? (
              <p className="final-remove-uac-note"><AlertTriangle size={17} /> Nothing in this list can be deleted right now, so Windows won&apos;t ask for permission. The reasons are below.</p>
            ) : preview.requiresElevation && selection.needsArchiveV2Objects > 0 ? (
              <p className="final-remove-uac-note"><ShieldCheck size={17} /> Windows will ask for permission once, so Code Hangar can make and test the safety archives. Saying no deletes nothing.</p>
            ) : (
              <p className="final-remove-uac-note"><ShieldCheck size={17} /> Every item already has a checked safety archive, so Windows shouldn&apos;t need to ask.</p>
            )}

            <VolumeImpactTable volumes={volumes} />

            <section className="final-remove-project-results" aria-labelledby="final-remove-selected-copies-heading">
              <h3 id="final-remove-selected-copies-heading">{selection.capacityExceeded || reviewNeedsRecheck || deleteCount === 0 ? "Copies that can be deleted now" : "Copies selected for permanent delete"}</h3>
              <p>
                {finalRemoveItemCount(deleteCount)} across {selectedProjects.length} project{selectedProjects.length === 1 ? "" : "s"}.
                {deleteCount === 0
                  ? " Nothing can be deleted from this review."
                  : selection.capacityExceeded || reviewNeedsRecheck
                    ? " This review cannot start a delete. Search and pages still let you inspect its copies."
                    : " Search and pages change only what you see here; the delete always uses the full reviewed list."}
              </p>
              {selectedProjects.length > 0 ? <p>Showing {visibleProjects.first + 1}–{visibleProjects.first + visibleProjects.items.length} of {visibleProjects.total} projects with copies that can be deleted now.</p> : null}
              <ul aria-label="Projects with copies that can be deleted now">
                {visibleProjects.items.map((project) => (
                  <li key={project.groupId}>
                    <strong>{project.projectName}</strong>
                    <span>{displayLocalPath(project.originalRoot)}</span>
                    <small>{finalRemoveItemCount(selectedCountByProject.get(project.groupId) ?? 0)} can be deleted now from this project</small>
                  </li>
                ))}
              </ul>
              {visibleProjects.pageCount > 1 ? (
                <nav aria-label="Review project pages">
                  <button type="button" className="secondary-button" disabled={visibleProjects.page === 0} data-help="Shows the previous page of projects with copies that can be deleted now." onClick={() => setProjectPage(visibleProjects.page - 1)}>Previous projects</button>
                  <span> Page {visibleProjects.page + 1} of {visibleProjects.pageCount} </span>
                  <button type="button" className="secondary-button" disabled={visibleProjects.page + 1 === visibleProjects.pageCount} data-help="Shows the next page of projects with copies that can be deleted now." onClick={() => setProjectPage(visibleProjects.page + 1)}>Next projects</button>
                </nav>
              ) : null}
              {deleteCount > 0 ? (
                <>
                  <label htmlFor="final-remove-copy-search">Find a copy in the reviewed list</label>
                  <input
                    id="final-remove-copy-search"
                    type="search"
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    placeholder="Project or file path"
                    data-help="Searches the reviewed copies by project or path. It does not change what will be deleted."
                  />
                  <p role="status" aria-live="polite">
                    {visibleCopies.matches === 0
                      ? "No copies match this search. The full reviewed list is still selected."
                      : `Showing ${visibleCopies.first + 1}–${visibleCopies.first + visibleCopies.objects.length} of ${visibleCopies.matches.toLocaleString()} ${query.trim() ? "matching " : ""}copies.`}
                  </p>
                  <ul aria-label="Copies selected for permanent delete">
                    {visibleCopies.objects.map((object) => (
                      <li key={object.entryId}>
                        <strong>{previewProjectsByGroupId.get(object.groupId)?.projectName ?? object.groupId}: {displayLocalPath(object.relativePath)}</strong>
                        <span>{object.kind === "directory" ? "Folder copy" : "File copy"} · {object.heldVolumeLabel} · {object.eligibility === "ready" ? "Safety archive checked" : "Safety archive required first"}</span>
                      </li>
                    ))}
                  </ul>
                  {visibleCopies.pageCount > 1 ? (
                    <nav aria-label="Review copy pages">
                      <button type="button" className="secondary-button" disabled={visibleCopies.page === 0} data-help="Shows the previous page of copies in this reviewed list." onClick={() => setPage(visibleCopies.page - 1)}>Previous page</button>
                      <span> Page {visibleCopies.page + 1} of {visibleCopies.pageCount} </span>
                      <button type="button" className="secondary-button" disabled={visibleCopies.page + 1 === visibleCopies.pageCount} data-help="Shows the next page of copies in this reviewed list." onClick={() => setPage(visibleCopies.page + 1)}>Next page</button>
                    </nav>
                  ) : null}
                </>
              ) : <p>No copies from these projects can be deleted in this review.</p>}
            </section>

            {selection.capacityExceeded ? (
              <section className="final-remove-capacity-blocked" role="alert" aria-labelledby="final-remove-capacity-heading">
                <AlertTriangle size={18} aria-hidden="true" />
                <div>
                  <h3 id="final-remove-capacity-heading">Too many items for one permanent delete</h3>
                  <p>
                    {selection.capacityBlockedObjects > 0
                      ? `${finalRemoveItemCount(selection.capacityBlockedObjects)} ${selection.capacityBlockedObjects === 1 ? "is" : "are"} over the limit. `
                      : `This list has ${finalRemoveItemCount(deleteCount)} that could be deleted. `}
                    {selection.capacityLimit === null
                      ? "Code Hangar didn't get a valid limit."
                      : selection.capacityBlockedObjects > 0
                        ? `The limit is ${finalRemoveItemCount(selection.capacityLimit)} at a time.`
                        : `The limit is ${finalRemoveItemCount(selection.capacityLimit)} at a time (${selection.capacityOverflow} over).`}
                  </p>
                  <p>Nothing can be deleted from this list. Try one project at a time. If one project is still over the limit, its files stay in the recovery folder for now.</p>
                </div>
              </section>
            ) : null}

            {selection.projects.some((project) => project.blockedSubtrees.length > 0) ? (
              <section className="final-remove-blocked" aria-labelledby="final-remove-blocked-heading">
                <h3 id="final-remove-blocked-heading">Folders that stay in the recovery folder</h3>
                <ul>
                  {selection.projects.flatMap((project) => project.blockedSubtrees.map((subtree) => (
                    <li key={`${project.groupId}:${subtree.root}`}>
                      <strong>{project.projectName}: {displayLocalPath(subtree.root)}</strong>
                      <span>{finalRemoveItemCount(subtree.count)}: {subtree.reasonCodes.map(finalRemoveReasonLabel).join(", ")}</span>
                    </li>
                  )))}
                </ul>
                <p>The folders that hold them stay too.</p>
              </section>
            ) : null}

            {blockedReasons.length > 0 ? (
              <section className="final-remove-blocked" aria-labelledby="final-remove-blocked-reasons-heading">
                <h3 id="final-remove-blocked-reasons-heading">Why these items must stay</h3>
                <ul>
                  {blockedReasons.map((summary) => (
                    <li key={summary.reasonCode}>
                      <strong>{finalRemoveItemCount(summary.count)}: {finalRemoveReasonLabel(summary.reasonCode)}</strong>
                      <span>{finalRemoveReasonNextStep(summary.reasonCode)}</span>
                      {summary.detail ? <TechnicalDetails text={summary.detail} /> : null}
                    </li>
                  ))}
                </ul>
              </section>
            ) : null}

            {progress ? (
              <div className="final-remove-progress" role="status" aria-live="polite">
                <div>
                  <strong>{finalRemovePhaseLabel(progress.phase)}</strong>
                  <span>{progress.completed} of {finalRemoveItemCount(progress.total)}</span>
                </div>
                <div
                  className="final-remove-progress-track"
                  role="progressbar"
                  aria-label="Permanent delete progress"
                  aria-valuemin={0}
                  aria-valuemax={Math.max(1, Number.isFinite(progress.total) ? progress.total : 1)}
                  aria-valuenow={Math.min(
                    Math.max(1, Number.isFinite(progress.total) ? progress.total : 1),
                    Math.max(0, Number.isFinite(progress.completed) ? progress.completed : 0)
                  )}
                >
                  <span style={{ width: `${progress.total > 0 ? Math.min(100, (progress.completed / progress.total) * 100) : 0}%` }} />
                </div>
                {progress.currentPath ? <small>{displayLocalPath(progress.currentPath)}</small> : null}
              </div>
            ) : null}

            {error ? (
              <div className="final-remove-error" role="alert">
                <BackendMessageDetails className="scan-error" message={error} context={{ action: "delete permanently" }} />
              </div>
            ) : null}

            {reviewNeedsRecheck && !busy ? (
              <p className="final-remove-error" role="alert">This review can no longer be used. Close this window, press Refresh in Recovery, then open Delete permanently to review a new list.</p>
            ) : null}

            {!busy && deleteCount > 0 && slotHasContent(slotContent) ? (
              <div className="final-remove-second-opinion"><DialogCloseContext.Provider value={closeFromSlot}>{slotContent}</DialogCloseContext.Provider></div>
            ) : null}

            {deleteCount > 0 ? (
              <label className="confirm-action-acknowledge final-remove-acknowledge" data-help="Tick this to confirm you've read what will be deleted. Nothing is deleted until you press the delete button.">
                <input
                  type="checkbox"
                  checked={acknowledged}
                  disabled={busy || selection.capacityExceeded || reviewNeedsRecheck}
                  onChange={(event) => setAcknowledged(event.target.checked)}
                />
                <span>
                  I understand {finalRemoveItemCount(deleteCount)} will be deleted from {volumeLabel} for good.
                  {selection.blockedObjects > 0
                    ? ` ${finalRemoveItemCount(selection.blockedObjects)} that must stay, and all safety archives, are kept.`
                    : " All safety archives are kept."}
                </span>
              </label>
            ) : (
              <p className="confirm-action-acknowledge final-remove-acknowledge" role="status">
                There&apos;s nothing to confirm. All {finalRemoveItemCount(selection.blockedObjects)} stay in the recovery folder, and so do the safety archives.
              </p>
            )}

            <div className="confirm-action-actions final-remove-dialog-actions">
              {busy ? (
                <button ref={stopButtonRef} type="button" className="secondary-button" disabled={!canStop || stopPending} onClick={() => void onStop()} data-help={stopHelp}>
                  {stopLabel}
                </button>
              ) : (
                <button type="button" className="secondary-button" onClick={onCancel} data-help="Close without deleting anything. Everything stays in the recovery folder.">Cancel</button>
              )}
              <button
                type="button"
                className="danger-button"
                disabled={busy || !acknowledged || deleteCount === 0 || selection.capacityExceeded || reviewNeedsRecheck}
                data-help={deleteCount === 0
                  ? "Nothing in this list can be deleted. The reasons are listed above."
                  : "Deletes the full reviewed list, including copies on other pages or hidden by search. Safety archives and your backup are kept."}
                onClick={() => {
                  if (reviewNeedsRecheck || finalRemovePreviewIsExpired(preview.expiresAt, now())) {
                    setPreviewExpired(true);
                    setAcknowledged(false);
                    return;
                  }
                  void onConfirm(selection.selectedTopologyGroupIds);
                }}
              >
                {busy
                  ? (stopPending ? "Stopping…" : deletionStarted ? "Deleting…" : "Making safety archives…")
                  : deleteCount === 0
                    ? "Nothing to delete"
                    : `Delete ${finalRemoveItemCount(deleteCount)} permanently`}
              </button>
            </div>
            {busy ? (
              <p className="muted final-remove-stop-note">
                {!canStop
                  ? "Starting… you can stop it in a moment. No other permanent delete can start meanwhile."
                  : stopPending
                  ? "Stopping. Code Hangar won't start on any more files. It finishes only the files it's deleting right now, because they must go together. Everything else stays in the recovery folder, and so do the safety archives."
                  : executionUnknown
                  ? "Code Hangar can't confirm how this permanent delete ended. Don't start it again. No other permanent delete can start until Code Hangar knows."
                  : deletionStarted
                    ? "Items already deleted can't come back. Stop finishes only the current group of files, which must go together. Everything not yet deleted stays in the recovery folder, and so do the safety archives."
                    : "Nothing has been deleted yet, so cancelling now deletes nothing. If deleting starts before your cancel arrives, the result lists exactly what was deleted. Safety archives stay."}
              </p>
            ) : null}
          </>
        )}
      </div>
    </div>
  );
}

/** An optional slot renders only when the host passed something visible. */
function slotHasContent(node: ReactNode): boolean {
  return node !== null && node !== undefined && typeof node !== "boolean" && node !== "";
}

export { VolumeImpactTable };
