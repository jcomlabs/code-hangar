import type { ScanStatus } from "./types";

export function shouldCelebrateStandaloneScan(jobId: string, deepScanJobId?: string | null) {
  return jobId !== deepScanJobId;
}

export function formatScanDuration(ms: number) {
  const totalSeconds = Math.max(0, Math.round(ms / 1000));
  if (totalSeconds < 60) return `${totalSeconds}s`;
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  if (minutes < 60) return seconds === 0 ? `${minutes}m` : `${minutes}m ${seconds}s`;
  const hours = Math.floor(minutes / 60);
  const remainingMinutes = minutes % 60;
  return remainingMinutes === 0 ? `${hours}h` : `${hours}h ${remainingMinutes}m`;
}

export function compactScanPath(path: string, maxLength = 56) {
  if (path.length <= maxLength) return path;
  const tailLength = Math.max(16, maxLength - 12);
  return `...${path.slice(-tailLength)}`;
}

/** Sizes the way Windows Explorer shows them: 1 KB = 1,024 bytes. */
export function formatScanBytes(bytes: number) {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${Math.round(value)} ${units[unit]}` : `${value.toFixed(value >= 10 ? 1 : 2)} ${units[unit]}`;
}

/** Says what a finished scan's numbers count; the Settings row shows it as help. */
export const SCAN_TOTALS_HELP = "The count is every file and folder the scan listed. The size is what the files it read hold. Build and dependency folders, such as dist or node_modules, count as one item each and their contents aren't in that size, so the project itself can be bigger.";

function countNoun(count: number, one: string, many: string) {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`;
}

/** A scan that ended says how long it took, never "so far". */
function finishedScanTimeText(state: ScanStatus["state"], elapsedMs: number) {
  const duration = elapsedMs < 1000 ? "under a second" : formatScanDuration(elapsedMs);
  if (state === "completed") return `took ${duration}`;
  if (state === "cancelled") return `stopped after ${duration}`;
  return `ran for ${duration}`;
}

function formatScanPercent(percent: number, completed = false) {
  if (completed) return "100%";
  const capped = Math.min(99, percent);
  return `${capped >= 10 ? capped.toFixed(0) : capped.toFixed(1)}%`;
}

export function scanProgressParts(status: ScanStatus) {
  const isPartial = status.partial || status.state === "partial";
  const terminal = ["completed", "cancelled", "failed", "unknown", "partial"].includes(status.state);
  const endMs = terminal ? status.updatedAtMs : Date.now();
  const elapsedMs = Math.max(0, endMs - status.startedAtMs);
  const lastProgressAtMs = status.lastProgressAtMs ?? status.updatedAtMs;
  const updateAgeMs = terminal ? 0 : Math.max(0, Date.now() - lastProgressAtMs);
  const phaseStartedAtMs = status.phaseStartedAtMs ?? status.updatedAtMs;
  const phaseElapsedMs = Math.max(0, endMs - phaseStartedAtMs);
  const waitingOnFilesystem = updateAgeMs >= 6_000;
  const elapsedSeconds = Math.max(1, elapsedMs / 1000);
  const rate = status.scannedFiles / elapsedSeconds;
  const currentPath = status.currentPath ? compactScanPath(status.currentPath) : null;
  const bottleneckText = scanBottleneckText(status, updateAgeMs, phaseElapsedMs, rate);
  const measuredTimingText = scanMeasuredTimingText(status);
  const elapsedText = terminal ? finishedScanTimeText(status.state, elapsedMs) : `${formatScanDuration(elapsedMs)} so far`;

  if (status.scanPhase === "estimating") {
    const bytesText = status.estimatedTotalBytes ? formatScanBytes(status.estimatedTotalBytes) : null;
    const countText = status.estimatedTotalFiles
      ? `About ${status.estimatedTotalFiles.toLocaleString()} files to scan${bytesText ? ` · ${bytesText}` : ""}`
      : "Counting files before the scan";
    return {
      percent: null,
      countText,
      progressText: "Counting files",
      rateText: waitingOnFilesystem ? `waiting for the disk ${formatScanDuration(updateAgeMs)}` : "counting files first",
      timeText: elapsedText,
      bottleneckText,
      estimateText: waitingOnFilesystem
        ? "the disk or a cloud folder (like OneDrive) hasn't answered for a while"
        : "counting first so progress can be shown",
      currentPath,
      detailText: [
        countText,
        waitingOnFilesystem ? `waiting for the disk ${formatScanDuration(updateAgeMs)}` : "counting files first",
        elapsedText,
        waitingOnFilesystem ? "if it stays stuck, press Stop" : null,
        measuredTimingText ?? bottleneckText,
        currentPath
      ].filter(Boolean).join(" · ")
    };
  }

  const rateText = waitingOnFilesystem
    ? `waiting for the disk ${formatScanDuration(updateAgeMs)}`
    : status.scannedFiles > 0
      ? `${Math.round(rate).toLocaleString()} files/s`
      : "measuring speed";
  const estimate = status.estimatedTotalFiles && status.estimatedTotalFiles > 0 ? status.estimatedTotalFiles : null;
  if (status.scanPhase === "persisting" || status.scanPhase === "finalizing") {
    const bytesText = status.estimatedTotalBytes ? formatScanBytes(status.estimatedTotalBytes) : null;
    const countText = estimate && status.scannedFiles <= estimate
      ? `${status.scannedFiles.toLocaleString()} of ${estimate.toLocaleString()} files scanned${bytesText ? ` · ${bytesText}` : ""}`
      : `${status.scannedFiles.toLocaleString()} files scanned${bytesText ? ` · ${bytesText}` : ""}`;
    const progressText = status.scanPhase === "persisting" ? "Saving results" : "Adding up folder sizes";
    const estimateText = status.scanPhase === "persisting"
      ? "saving what was scanned"
      : "adding up folder sizes and finding project docs";
    return {
      percent: null,
      countText,
      progressText,
      rateText,
      timeText: elapsedText,
      bottleneckText,
      estimateText: waitingOnFilesystem ? `${estimateText}; no update for a while` : estimateText,
      currentPath,
      detailText: [countText, progressText, rateText, elapsedText, measuredTimingText ?? bottleneckText, waitingOnFilesystem ? "still working; Stop still works" : estimateText].filter(Boolean).join(" · ")
    };
  }

  const estimateWasReached = Boolean(estimate && status.scannedFiles >= estimate && status.state !== "completed");
  const estimateWasExceeded = Boolean(estimate && status.scannedFiles > estimate && status.state !== "completed");
  const percent = estimate && !estimateWasReached
    ? status.state === "completed"
      ? 100
      : Math.min(99.5, (status.scannedFiles / estimate) * 100)
    : null;
  const remainingMs = !isPartial && estimate && rate > 0 && status.scannedFiles < estimate
    ? ((estimate - status.scannedFiles) / rate) * 1000
    : null;
  const bytesText = status.estimatedTotalBytes ? formatScanBytes(status.estimatedTotalBytes) : null;
  // A finished scan says what it counted: every file and folder it listed, and
  // the size of the files it read one by one. What's inside build and
  // dependency folders (dist, node_modules) is measured separately, so it
  // isn't in that size; see SCAN_TOTALS_HELP.
  const countText = status.state === "completed"
    ? `${countNoun(status.scannedFiles, "file or folder", "files and folders")}${bytesText ? ` · ${bytesText} read` : ""}`
    : estimate
    ? isPartial
      ? `at least ${status.scannedFiles.toLocaleString()} of ${estimate.toLocaleString()} files${bytesText ? ` · ${bytesText}` : ""}`
      : estimateWasExceeded
      ? `${status.scannedFiles.toLocaleString()} files · more than the ${estimate.toLocaleString()} estimated`
      : `${status.scannedFiles.toLocaleString()} of ${estimate.toLocaleString()} files${bytesText ? ` · ${bytesText}` : ""}`
    : isPartial
      ? `at least ${status.scannedFiles.toLocaleString()} files`
      : `${status.scannedFiles.toLocaleString()} files`;
  const progressText = isPartial
    ? percent == null ? "Not fully scanned" : `Not fully scanned · ${formatScanPercent(percent)}`
    : estimateWasReached ? "Wrapping up" : percent == null ? null : formatScanPercent(percent, status.state === "completed");
  const timeText = terminal
    ? elapsedText
    : remainingMs == null
      ? elapsedText
      : `about ${formatScanDuration(remainingMs)} left`;
  const estimateText = isPartial
    ? "not fully scanned; continue the scan to finish this folder"
    : estimateWasReached
      ? "every estimated file was seen; saving results and final checks remain"
      : waitingOnFilesystem
        ? "the disk or a cloud folder (like OneDrive) hasn't answered for a while"
        : estimate
        ? "based on the current estimate"
        : "total not known yet";

  return {
    percent,
    countText,
    progressText,
    rateText,
    timeText,
    bottleneckText,
    estimateText,
    currentPath,
    detailText: [countText, progressText, rateText, timeText, measuredTimingText ?? bottleneckText, estimateText, currentPath].filter(Boolean).join(" · ")
  };
}

function scanBottleneckText(status: ScanStatus, updateAgeMs: number, phaseElapsedMs: number, rate: number) {
  if (status.state === "completed") return "finished";
  if (status.state === "cancelled") return "stopped by you";
  if (status.state === "failed") return "didn't finish";
  if (status.scanPhase === "persisting") return status.persistMs ? `SQLite writes measured ${formatScanDuration(status.persistMs)}` : "likely bottleneck: SQLite writes";
  if (status.scanPhase === "finalizing") return status.finalizeMs ? `final accounting measured ${formatScanDuration(status.finalizeMs)}` : "likely bottleneck: final accounting";
  if (status.scanPhase === "cancelling") return "stopping at the next safe point";
  if (status.currentPath?.toLowerCase().includes("\\onedrive\\")) {
    return updateAgeMs >= 6_000 ? "likely bottleneck: OneDrive filesystem" : "source: OneDrive-backed folder";
  }
  if (updateAgeMs >= 6_000) return "likely bottleneck: waiting for the filesystem";
  if (status.scanPhase === "estimating" && phaseElapsedMs >= 3_000) return "counting files before the scan";
  if ((status.workerCount ?? 0) > 1 && rate > 0 && rate < 50) return "likely bottleneck: disk or cloud sync";
  if ((status.workerCount ?? 0) > 1 && rate >= 50) return "several workers active";
  return "watching scan speed";
}

function scanMeasuredTimingText(status: ScanStatus) {
  const parts: string[] = [];
  if (status.estimateMs != null && status.estimateMs > 0) parts.push(`estimate ${formatScanDuration(status.estimateMs)}`);
  if (status.scanMs != null && status.scanMs > 0) parts.push(`walk ${formatScanDuration(status.scanMs)}`);
  if (status.bodyReadMs != null && status.bodyReadMs > 0) parts.push(`read ${formatScanDuration(status.bodyReadMs)}`);
  if (status.persistMs != null && status.persistMs > 0) parts.push(`SQLite ${formatScanDuration(status.persistMs)}`);
  if (status.finalizeMs != null && status.finalizeMs > 0) {
    const details = [
      status.accountingSelectMs != null ? `select ${formatScanDuration(status.accountingSelectMs)}` : null,
      status.accountingComputeMs != null ? `compute ${formatScanDuration(status.accountingComputeMs)}` : null,
      status.accountingUpdateMs != null ? `update ${formatScanDuration(status.accountingUpdateMs)}` : null
    ].filter(Boolean).join(", ");
    parts.push(`final accounting ${formatScanDuration(status.finalizeMs)}${details ? ` (${details})` : ""}`);
  }
  return parts.length ? `measured: ${parts.join(" · ")}` : null;
}
