import { AlertTriangle, CheckCircle2, Loader2, Radar, X } from "lucide-react";
import { deepScanUsesIndeterminateProgress, type DeepScanPhase } from "../addProjectsDialog";
import { deepScanTerminalPercent, deepScanTerminalPresentation, type DeepScanBuildProjectState, type DeepScanOutcome } from "../deepScanState";
import { scanProgressParts } from "../scanProgress";
import type { ScanStatus } from "../types";
import { useDialogFocusTrap } from "../useDialogFocusTrap";

export interface DeepScanStage {
  label: string;
}
export interface DeepScanProgress {
  stages: DeepScanStage[];
  phase: DeepScanPhase;
  outcome?: DeepScanOutcome | null;
  projectsFound: number;
  sessionsFound: number;
  addedCount: number;
  /** End-card counts, set once the search has read the AI apps' lists. */
  alreadyInCodeHangar?: number;
  toReview?: number;
  note: string;
  // During "building", the inventory scan job whose live progress the panel shows.
  scanJobId?: string | null;
  // Roots retained for a deliberate retry/resume when the inventory did not complete.
  retryRootIds?: number[];
  /** The person pressed Stop; it takes effect at the next safe point. */
  stopRequested?: boolean;
}

export interface BuildProject {
  id: number;
  name: string;
  state: DeepScanBuildProjectState;
  done: boolean;
  current: boolean;
}

// The Find all my projects panel ("Deep Scan" in code). Discovery exposes no
// per-source completion events, so the places it looks in stay a plain list
// while the bar is indeterminate. Scanning then uses measured backend progress
// when available. It never closes by itself: the end card says what happened
// and offers the next step.
function DeepScanProgressOverlay({
  progress,
  scanStatus,
  buildProjects,
  onHide,
  onRetry,
  onStop,
  onOpenProjects,
  onReviewSuggestions,
  detailed = false
}: {
  progress: DeepScanProgress;
  scanStatus: ScanStatus | null;
  buildProjects: BuildProject[];
  onHide: () => void;
  onRetry: () => void;
  onStop: () => void;
  onOpenProjects?: () => void;
  onReviewSuggestions?: () => void;
  /** Detailed view also shows speed and thread counts. */
  detailed?: boolean;
}) {
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onHide);
  const presentation = deepScanTerminalPresentation(progress.phase, progress.outcome);
  const finished = presentation.terminal;
  const inventoryReady = presentation.inventoryReady;
  const building = progress.phase === "building" || (finished && progress.scanJobId != null);
  // One panel for the whole search: the places it looks in and the running
  // totals stay visible, and once scanning starts its live readout and the
  // per-project list fill in below.
  const parts = building && scanStatus ? scanProgressParts(scanStatus) : null;
  const terminalPercent = finished && scanStatus
    ? deepScanTerminalPercent(progress.outcome, scanStatus.scannedFiles, scanStatus.estimatedTotalFiles)
    : null;
  const indeterminate = !finished && deepScanUsesIndeterminateProgress(progress.phase, parts?.percent);
  const percent = finished
    ? terminalPercent
    : building
      ? parts?.percent ?? 0
      : 0;
  const showProgressBar = !finished || percent != null;
  const processedCount = buildProjects.filter((project) => project.state === "processed" || project.state === "indexed").length;
  const toReview = progress.toReview ?? 0;
  const title = presentation.title
    ?? (building
      ? "Step 3 of 3 · Scanning your projects…"
      : progress.phase === "registering"
        ? "Step 2 of 3 · Adding your projects…"
        : "Step 1 of 3 · Checking your AI apps…");
  const projectStateLabels: Record<DeepScanBuildProjectState, string> = {
    queued: "waiting",
    indexing: "scanning…",
    processed: "scanned, finishing up",
    indexed: "ready",
    partial: "not fully scanned",
    stopped: "stopped",
    failed: "didn't finish"
  };
  const footText = building
    ? inventoryReady
      ? buildProjects.length > 0
        ? `${buildProjects.length} of ${buildProjects.length} ready. You can open them now.`
        : "Every file was scanned."
      : finished
        ? progress.outcome === "partial"
          ? "What was already scanned is kept. Resume to finish."
          : progress.outcome === "cancelled"
            ? "What was already scanned is kept, and the projects stay added."
            : progress.outcome === "failed"
              ? "The scan didn't finish. The projects stay added; try again when you're ready."
              : "No finished scan was recorded."
        : buildProjects.length > 0
          ? `${processedCount} of ${buildProjects.length} projects scanned so far. Stop keeps what's already scanned.`
          : "Scanning… Stop keeps what's already scanned."
    : finished
      ? progress.outcome === "mapped"
        ? "Found in total includes projects already in Code Hangar. An empty suggestion list means nothing new was found with the current filters."
        : progress.outcome === "inventory-not-started"
          ? "Their files weren't scanned. The projects stay added; press Scan them now to try again."
          : progress.outcome === "failed"
            ? "Nothing was scanned."
            : progress.outcome === "stopped"
              ? "Stopping changed nothing. Start again whenever you like."
              : "Finished."
      : progress.phase === "registering"
        ? "Adding the projects you clearly worked on…"
        : "Checking the project lists your AI apps keep…";
  return (
    <div className="dialog-backdrop deep-scan-backdrop" role="presentation">
      <div
        ref={dialogRef}
        className="deep-scan-panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby="deep-scan-progress-title"
        onKeyDown={onDialogKeyDown}
      >
        <header className="deep-scan-head">
          <div className="deep-scan-spinner" data-phase={progress.phase} data-outcome={progress.outcome ?? undefined} aria-hidden="true">
            {inventoryReady ? <CheckCircle2 size={28} /> : finished ? <AlertTriangle size={28} /> : <Radar size={28} />}
          </div>
          <div className="deep-scan-head-copy">
            <strong id="deep-scan-progress-title">{title}</strong>
            <span className="muted" aria-live="polite">{progress.note}</span>
          </div>
          <button
            data-dialog-initial-focus
            type="button"
            className="icon-button deep-scan-close"
            onClick={onHide}
            aria-label={finished ? "Close the results" : "Hide progress"}
            data-help={finished ? "Close this summary panel." : "Hide this panel. The search keeps going; open Add projects › Show progress to see it again."}
          >
            <X size={16} />
          </button>
        </header>
        {showProgressBar ? (
          <div className="deep-scan-bar" aria-hidden="true">
            <div
              className={`deep-scan-bar-fill ${indeterminate ? "indeterminate" : ""}`}
              style={indeterminate ? undefined : { width: `${percent ?? 0}%` }}
            />
          </div>
        ) : null}
        {building ? (
          <>
            <div className="deep-scan-build-readout">
              <strong>{presentation.readoutLabel ?? parts?.progressText ?? "Scanning…"}</strong>
              <span className="muted">{parts?.countText ?? "Getting ready…"}</span>
            </div>
            <div className="deep-scan-build-stats">
              {detailed && parts?.rateText ? <span>{parts.rateText}</span> : null}
              {parts?.timeText ? <span>{parts.timeText}</span> : null}
              {detailed && scanStatus?.workerCount ? <span>{scanStatus.workerCount} threads</span> : null}
            </div>
          </>
        ) : null}
        {progress.stages.length > 0 ? (
          <div className="deep-scan-sources">
            <p className="deep-scan-sources-head">{finished ? "Looked in:" : "Looking in:"}</p>
            <ul className="deep-scan-stages">
              {progress.stages.map((stage) => (
                <li key={stage.label} data-done="false">
                  <span className="deep-scan-stage-icon" aria-hidden="true">
                    <span className="deep-scan-dot" />
                  </span>
                  <span className="deep-scan-stage-label">{stage.label}</span>
                </li>
              ))}
            </ul>
          </div>
        ) : null}
        <div className={`deep-scan-totals${finished ? " is-summary" : ""}`}>
          <div>
            <strong>{progress.projectsFound}</strong>
            <span className="muted">found in total</span>
          </div>
          <div>
            <strong>{progress.addedCount}</strong>
            <span className="muted">added for you</span>
          </div>
          {finished && progress.alreadyInCodeHangar != null ? (
            <div>
              <strong>{progress.alreadyInCodeHangar}</strong>
              <span className="muted">already in Code Hangar</span>
            </div>
          ) : null}
          {finished && progress.toReview != null ? (
            <div>
              <strong>{toReview}</strong>
              <span className="muted">to review</span>
            </div>
          ) : null}
          {!finished ? (
            <div>
              <strong>{progress.sessionsFound}</strong>
              <span className="muted">AI conversation{progress.sessionsFound === 1 ? "" : "s"}</span>
            </div>
          ) : null}
        </div>
        {building && buildProjects.length > 0 ? (
          <ul className="deep-scan-build-projects">
            {buildProjects.map((project) => (
              <li
                key={project.id}
                data-done={project.done ? "true" : "false"}
                data-current={project.current ? "true" : "false"}
                data-state={project.state}
              >
                <span className="deep-scan-stage-icon" aria-hidden="true">
                  {project.done ? (
                    <CheckCircle2 size={14} />
                  ) : project.current ? (
                    <Loader2 size={14} className="spin" />
                  ) : project.state === "failed" ? (
                    <AlertTriangle size={14} />
                  ) : (
                    <span className="deep-scan-dot" />
                  )}
                </span>
                <span className="deep-scan-stage-label">{project.name}</span>
                <span className="deep-scan-stage-state">
                  {projectStateLabels[project.state]}
                </span>
              </li>
            ))}
          </ul>
        ) : null}
        <div className="deep-scan-build-foot">
          <span className="muted">{footText}</span>
          <div className="deep-scan-build-actions">
            {finished && presentation.actionLabel ? (
              <button
                type="button"
                className="deep-scan-ghost"
                onClick={onRetry}
                data-help={presentation.action === "resume"
                  ? "Scans the same projects again. What was already scanned stays available until the new scan finishes."
                  : progress.retryRootIds?.length
                    ? "Scans only the projects that were already added. They stay added either way."
                    : "Runs Find all my projects again. Nothing is sent anywhere."}
              >
                {presentation.actionLabel}
              </button>
            ) : null}
            {finished && onReviewSuggestions && toReview > 0 ? (
              <button type="button" className="deep-scan-ghost" onClick={onReviewSuggestions} data-help="Close this panel and see the suggestions on Find projects. Nothing is added until you choose.">
                Review {toReview} suggestion{toReview === 1 ? "" : "s"}
              </button>
            ) : null}
            {finished && onOpenProjects && (progress.addedCount > 0 || inventoryReady) ? (
              <button type="button" className="deep-scan-ghost primary" onClick={onOpenProjects} data-help="Close this panel and go to your projects.">
                Open my projects
              </button>
            ) : null}
            <button type="button" className="deep-scan-ghost" onClick={onHide} data-help={finished ? "Close this summary panel." : "Keep the search running in the background. Open Add projects › Show progress to see it again."}>
              {finished ? "Close" : "Hide and keep working"}
            </button>
            {building && !finished && progress.scanJobId ? (
              <button type="button" className="deep-scan-ghost danger" onClick={onStop} disabled={scanStatus?.state === "cancelling"} data-help={scanStatus?.state === "cancelling" ? "Stopping at the next safe point. You can hide this panel while it finishes." : "Stops the scan at the next safe point. What was already scanned is kept and marked as not fully scanned."}>
                {scanStatus?.state === "cancelling" ? "Stopping" : "Stop scanning"}
              </button>
            ) : null}
          </div>
        </div>
      </div>
    </div>
  );
}

export default DeepScanProgressOverlay;
