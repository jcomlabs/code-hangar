import { AlertTriangle, CheckCircle2, ChevronDown, ChevronUp, LockKeyhole, Play, RefreshCcw, RotateCcw, ShieldCheck, Trash2, XCircle } from "lucide-react";
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

import { api } from "../../api";
import { beginFileWrite } from "../../editLifecycle";
import { createAsyncViewScope } from "../../asyncViewScope";
import { ConceptHelp } from "../../BeginnerHelp";
import type { ControlledCheckRun, CorrectionStaticCheckReport, ProjectCheckDefinition } from "../../types";
import { useInlineConfirmFocus } from "../../useInlineConfirmFocus";

function statusIcon(status: string) {
  if (status === "passed") return <CheckCircle2 className="check-pass" size={15} />;
  if (status === "failed" || status === "timed_out") return <XCircle className="check-fail" size={15} />;
  return <AlertTriangle className="check-warn" size={15} />;
}

function statusLabel(status: string) {
  switch (status) {
    case "passed": return "Passed";
    case "failed": return "Failed";
    case "timed_out": return "Hit its time limit";
    case "not_applicable": return "Doesn't apply";
    default: return "See details";
  }
}

/** The day an approval was made, in plain words. Falls back to the raw value if it can't be read,
 *  so an odd timestamp never shows "Invalid Date" to the person. */
function approvalDate(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? value
    : date.toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" });
}

/** Shown in the quick-check-only list while reading. When editing is already
 * on, it points to Edit text instead of asking to turn editing on. */
export function ProjectTestsElsewhereHint({ editingOn = false, onRequestEditing }: { editingOn?: boolean; onRequestEditing?: () => void }) {
  return (
    <p className="correction-checks-locked-hint">
      <LockKeyhole size={13} aria-hidden="true" /> {editingOn ? "Project tests run your project's own code, so they're listed in Edit text." : "Project tests run your project's own code, so they need editing to be on."}{" "}
      {onRequestEditing ? (
        <button className="inline-link" type="button" data-help={editingOn ? "Open Edit text for this file, where your project's tests are listed. Editing is already on." : "Turn on editing for this project, then open Edit text, where your project's tests are listed."} onClick={onRequestEditing}>{editingOn ? "Open Edit text" : "Turn on editing"}</button>
      ) : null}
    </p>
  );
}

interface CorrectionChecksProps {
  projectId: number;
  nodeId: number;
  busy?: boolean;
  /** Reading only: offer the quick check (runs nothing) and leave project tests behind editing. */
  quickOnly?: boolean;
  /** Editing is on for this project, so the quickOnly hint points to Edit text. */
  editingOn?: boolean;
  onFileMutated: (nodeId: number) => void | Promise<void>;
  setStatusText: (value: string) => void;
  /** Offered in quickOnly mode: opens Edit text, turning editing on first if needed. */
  onRequestEditing?: () => void;
}

export const CorrectionChecks = memo(function CorrectionChecks(props: CorrectionChecksProps) {
  // Approval, run and rollback confirmations belong to this exact project/file.
  return <CorrectionChecksForFile key={`${props.projectId}:${props.nodeId}`} {...props} />;
});

function CorrectionChecksForFile({ projectId, nodeId, busy = false, quickOnly = false, editingOn = false, onFileMutated, setStatusText, onRequestEditing }: CorrectionChecksProps) {
  const [scope] = useState(createAsyncViewScope);
  useLayoutEffect(() => scope.activate(), [scope]);
  const [expanded, setExpanded] = useState(false);
  const [definitions, setDefinitions] = useState<ProjectCheckDefinition[]>([]);
  const [staticReport, setStaticReport] = useState<CorrectionStaticCheckReport | null>(null);
  const [runResult, setRunResult] = useState<ControlledCheckRun | null>(null);
  const [loading, setLoading] = useState(!quickOnly);
  const [runningId, setRunningId] = useState<string | null>(null);
  const [confirmingId, setConfirmingId] = useState<string | null>(null);
  const [approvalAcknowledged, setApprovalAcknowledged] = useState(false);
  const [confirmRunId, setConfirmRunId] = useState<string | null>(null);
  const [runAcknowledged, setRunAcknowledged] = useState(false);
  const [confirmRollback, setConfirmRollback] = useState(false);
  const [rollbackAcknowledged, setRollbackAcknowledged] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Keyboard focus (UI-7). Run, Approve and Undo last saved change can be open
  // at the same time, so each has its own focus bookkeeping. Opening focuses the
  // block's acknowledgement checkbox; Cancel or Escape goes back to the button
  // that opened it; once done, focus goes to the button that comes next, or to
  // the Check this file button when the others are off or gone.
  const toggleRef = useRef<HTMLButtonElement>(null);
  const runConfirm = useInlineConfirmFocus(
    confirmRunId === null ? null : `run:${confirmRunId}`,
    (triggerFor, closedKey) => [triggerFor(closedKey), toggleRef.current]
  );
  const approveConfirm = useInlineConfirmFocus(
    confirmingId === null ? null : `approve:${confirmingId}`,
    (triggerFor, closedKey) => [runConfirm.triggerFor(closedKey.replace(/^approve:/, "run:")), triggerFor(closedKey), toggleRef.current]
  );
  const rollbackConfirm = useInlineConfirmFocus(confirmRollback ? "rollback" : null, () => [toggleRef.current]);
  const cancelRun = () => {
    runConfirm.markCancelled();
    setConfirmRunId(null);
    setRunAcknowledged(false);
  };
  const cancelApprove = () => {
    approveConfirm.markCancelled();
    setConfirmingId(null);
    setApprovalAcknowledged(false);
  };
  const cancelRollback = () => {
    rollbackConfirm.markCancelled();
    setConfirmRollback(false);
    setRollbackAcknowledged(false);
  };

  const loadDefinitions = useCallback(async () => {
    const request = scope.begin("load");
    if (!request) return;
    setLoading(true);
    setError(null);
    try {
      const result = await api.projectChecksDetect(projectId);
      if (!request.current()) return;
      setDefinitions(result);
    } catch (cause) {
      if (!request.current()) return;
      setDefinitions([]);
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (request.current()) setLoading(false);
      request.finish();
    }
  }, [projectId, scope]);

  useEffect(() => {
    if (!quickOnly) void loadDefinitions();
  }, [loadDefinitions, quickOnly]);

  async function runStatic() {
    if (busy) return;
    const request = scope.begin("action", true);
    if (!request) return;
    setRunningId("static");
    setError(null);
    try {
      const report = await api.staticCorrectionCheck(nodeId);
      if (!request.current()) return;
      if (report.nodeId !== nodeId || report.projectId !== projectId) throw new Error("That result is for a different file. Run the check again.");
      setStaticReport(report);
      setStatusText(report.status === "failed" ? "Quick check found problems in this file." : "Quick check done. It ran none of your project's code.");
    } catch (cause) {
      if (!request.current()) return;
      const message = cause instanceof Error ? cause.message : String(cause);
      setError(message);
      setStatusText(message);
    } finally {
      if (request.current()) setRunningId(null);
      request.finish();
    }
  }

  async function approve(definition: ProjectCheckDefinition) {
    if (busy || confirmingId !== definition.id || !approvalAcknowledged) return;
    const request = scope.begin("action", true);
    if (!request) return;
    setRunningId(`approve:${definition.id}`);
    setError(null);
    let releaseWrite: (() => void) | undefined;
    try {
      releaseWrite = beginFileWrite(`Approving the check ${definition.label}`);
      const approved = await api.projectCheckApprove(projectId, definition.id, definition.fingerprint);
      if (!request.current()) return;
      setDefinitions((current) => current.map((item) => item.id === approved.id ? approved : item));
      setConfirmingId(null);
      setApprovalAcknowledged(false);
      setStatusText(`${approved.label} approved for this exact command. You still confirm each run.`);
    } catch (cause) {
      if (!request.current()) return;
      const message = cause instanceof Error ? cause.message : String(cause);
      setError(message);
      setStatusText(message);
      await loadDefinitions();
    } finally {
      releaseWrite?.();
      if (request.current()) setRunningId(null);
      request.finish();
    }
  }

  async function revoke(definition: ProjectCheckDefinition) {
    if (busy) return;
    const request = scope.begin("action", true);
    if (!request) return;
    setRunningId(`revoke:${definition.id}`);
    setError(null);
    let releaseWrite: (() => void) | undefined;
    try {
      releaseWrite = beginFileWrite(`Removing approval for the check ${definition.label}`);
      await api.projectCheckRevoke(projectId, definition.id);
      if (!request.current()) return;
      setDefinitions((current) => current.map((item) => item.id === definition.id ? { ...item, approved: false, approvedAt: null, previousApprovalAt: null } : item));
      setStatusText(`Approval for ${definition.label} removed. Code Hangar will ask again before it runs.`);
    } catch (cause) {
      if (!request.current()) return;
      const message = cause instanceof Error ? cause.message : String(cause);
      setError(message);
      setStatusText(message);
    } finally {
      releaseWrite?.();
      if (request.current()) setRunningId(null);
      request.finish();
    }
  }

  async function runProjectCheck(definition: ProjectCheckDefinition) {
    if (busy || confirmRunId !== definition.id || !runAcknowledged) return;
    const request = scope.begin("action", true);
    if (!request) return;
    setRunningId(definition.id);
    setConfirmRunId(null);
    setRunAcknowledged(false);
    setRunResult(null);
    setConfirmRollback(false);
    setRollbackAcknowledged(false);
    setError(null);
    let releaseWrite: (() => void) | undefined;
    try {
      // An approved check may write project files; keep its lifecycle intact too.
      releaseWrite = beginFileWrite(`Running the check ${definition.label}`);
      const result = await api.projectCheckRun(projectId, nodeId, definition.id, definition.fingerprint);
      if (!request.current()) return;
      if (result.nodeId !== nodeId || result.projectId !== projectId) throw new Error("That result is for a different file. Open that file again to see it.");
      setRunResult(result);
      setStatusText(`${definition.label}: ${statusLabel(result.status).toLowerCase()}.`);
      await loadDefinitions();
    } catch (cause) {
      if (!request.current()) return;
      const message = cause instanceof Error ? cause.message : String(cause);
      setError(message);
      setStatusText(message);
      await loadDefinitions();
    } finally {
      releaseWrite?.();
      if (request.current()) setRunningId(null);
      request.finish();
    }
  }

  async function rollbackCorrection() {
    if (busy || !confirmRollback || !rollbackAcknowledged || !runResult?.rollbackSnapshotId
      || runResult.nodeId !== nodeId || runResult.projectId !== projectId) return;
    const request = scope.begin("action", true);
    if (!request) return;
    setRunningId("rollback");
    setError(null);
    let releaseWrite: (() => void) | undefined;
    try {
      releaseWrite = beginFileWrite("Putting back the file from before the correction");
      const restored = await api.editSnapshotRestore(runResult.rollbackSnapshotId);
      if (!request.current()) return;
      await onFileMutated(restored.nodeId);
      if (!request.current()) return;
      setConfirmRollback(false);
      setRollbackAcknowledged(false);
      setRunResult(null);
      setStaticReport(null);
      setStatusText(restored.message);
    } catch (cause) {
      if (!request.current()) return;
      const message = cause instanceof Error ? cause.message : String(cause);
      setError(message);
      setStatusText(message);
    } finally {
      releaseWrite?.();
      if (request.current()) setRunningId(null);
      request.finish();
    }
  }

  const running = runningId !== null;
  return (
    <section className="correction-checks" aria-label="Check this file">
      <div className="inline-disclosure-heading">
        <button ref={toggleRef} className="correction-checks-toggle" type="button" aria-expanded={expanded} data-help={quickOnly ? "Show the quick check, which looks at this file's structure and links without running anything." : "Show the quick check and your project's own tests for this file. Opening this runs nothing."} onClick={() => setExpanded((value) => !value)}>
          <ShieldCheck size={15} />
          <span>Check this file</span>
          <small>{staticReport ? statusLabel(staticReport.status) : quickOnly ? "Quick check" : definitions.length > 0 ? `Quick check + ${definitions.length} project test${definitions.length === 1 ? "" : "s"}` : loading ? "Looking for tests…" : "Quick check only"}</small>
          {expanded ? <ChevronUp size={15} /> : <ChevronDown size={15} />}
        </button>
        <ConceptHelp concept="projectChecks" />
      </div>
      {expanded ? (
        <div className="correction-checks-body">
          {error ? <div className="correction-check-error" role="alert"><AlertTriangle size={15} /> {error}</div> : null}
          <div className="static-check-row">
            <div>
              <strong>Quick check (runs nothing)</strong>
              <span>Looks at this file's structure and the links it contains, as saved on disk. Runs none of your project's code.</span>
            </div>
            <button type="button" data-help={busy ? "Save or discard your changes first: the quick check reads the saved file." : "Check this file's structure and links now. Nothing is run or changed."} onClick={() => void runStatic()} disabled={busy || running}>
              {runningId === "static" ? <RefreshCcw className="spin" size={15} /> : <ShieldCheck size={15} />}
              {staticReport ? "Run it again" : "Run quick check"}
            </button>
          </div>
          {staticReport ? (
            <div className="static-check-results" role="status">
              {staticReport.checks.map((check) => (
                <div key={check.id}>
                  {statusIcon(check.status)}
                  <p><strong>{check.label}</strong><span>{check.detail}</span></p>
                  <small>{statusLabel(check.status)}</small>
                </div>
              ))}
            </div>
          ) : null}

          {quickOnly ? <ProjectTestsElsewhereHint editingOn={editingOn} onRequestEditing={onRequestEditing} /> : null}

          {!quickOnly && definitions.length > 0 ? <h3>Project tests (runs your code)</h3> : null}
          {!quickOnly ? definitions.map((definition) => (
            <div className="project-check-row" key={definition.id}>
              <div className="project-check-main">
                <div>
                  <strong>{definition.label}</strong>
                  <span><code>{definition.commandLabel}</code> · found in {definition.manifestPath}</span>
                </div>
                <div className="project-check-actions">
                  {definition.approved ? (
                    <>
                      <button type="button" ref={runConfirm.triggerRef(`run:${definition.id}`)} className="primary-button" data-help="Run this approved command once. You confirm the exact command first." onClick={() => { setConfirmRunId(definition.id); setRunAcknowledged(false); }} disabled={busy || running}>
                        {runningId === definition.id ? <RefreshCcw className="spin" size={15} /> : <Play size={15} />}
                        Run…
                      </button>
                      <button className="icon-button" type="button" aria-label={`Forget approval for ${definition.label}`} data-help="Forget the approval for this command. Code Hangar asks again before it can run." onClick={() => void revoke(definition)} disabled={busy || running}>
                        <Trash2 size={15} />
                      </button>
                    </>
                  ) : (
                    <button type="button" ref={approveConfirm.triggerRef(`approve:${definition.id}`)} data-help="Read what this command does, then approve it for this project. Approving runs nothing yet." onClick={() => { setConfirmingId(definition.id); setApprovalAcknowledged(false); }} disabled={busy || running}>Approve…</button>
                  )}
                </div>
              </div>
              <small>Stops after {definition.timeoutSeconds} s or {definition.memoryLimitMib} MB of memory, with at most {definition.processLimit} programs · {definition.approved ? "Approved" : "Needs your approval"}</small>
              {!definition.approved && definition.previousApprovalAt ? (
                <p className="project-check-previous-approval" role="status">
                  You approved this before, on {approvalDate(definition.previousApprovalAt)}. Something about it changed since, so Code Hangar asks again.
                </p>
              ) : null}
              {definition.approved && confirmRunId === definition.id ? (
                <div className="project-check-approval project-check-run-confirm" role="group" aria-label={`Run ${definition.label}`} onKeyDown={runConfirm.onConfirmKeyDown(cancelRun, running)}>
                  <div className="warning"><AlertTriangle size={15} /> This runs your project's code now. It may change files, or do things outside this file, that Code Hangar can't fully undo.</div>
                  <p>Command: <code>{definition.commandLabel}</code></p>
                  <label>
                    <input type="checkbox" autoFocus checked={runAcknowledged} onChange={(event) => setRunAcknowledged(event.target.checked)} />
                    I've checked this command and want to run it now
                  </label>
                  <div>
                    <button type="button" data-help="Don't run it. Nothing changes." onClick={cancelRun} disabled={running}>Cancel</button>
                    <button type="button" className="primary-button" data-help="Run the command above once, with the time and memory limits shown." onClick={() => void runProjectCheck(definition)} disabled={!runAcknowledged || running}>
                      <Play size={15} /> Run once
                    </button>
                  </div>
                </div>
              ) : null}
              {confirmingId === definition.id ? (
                <div className="project-check-approval" role="group" aria-label={`Approve ${definition.label}`} onKeyDown={approveConfirm.onConfirmKeyDown(cancelApprove, running)}>
                  <div className="warning"><AlertTriangle size={15} /> {definition.riskDisclosure}</div>
                  <p>If this file changes, Code Hangar can put back its previous version. It cannot promise to undo files or side effects created by the command itself.</p>
                  <p>Approval is remembered for this exact command in this project. You still confirm each run.</p>
                  <label>
                    <input type="checkbox" autoFocus checked={approvalAcknowledged} onChange={(event) => setApprovalAcknowledged(event.target.checked)} />
                    I understand this runs this project's code outside a sandbox
                  </label>
                  <div>
                    <button type="button" data-help="Don't approve it. Nothing changes." onClick={cancelApprove} disabled={running}>Cancel</button>
                    <button type="button" className="primary-button" data-help="Approve this exact command for this project. It doesn't run until you press Run and confirm." onClick={() => void approve(definition)} disabled={!approvalAcknowledged || running}>
                      {runningId === `approve:${definition.id}` ? "Approving…" : "Approve this exact command"}
                    </button>
                  </div>
                </div>
              ) : null}
            </div>
          )) : null}

          {runResult ? (
            <section className={`controlled-check-result ${runResult.status}`} aria-label="Project test result" role="status">
              <header>{statusIcon(runResult.status)}<strong>{runResult.label}: {statusLabel(runResult.status)}</strong><span>{(runResult.durationMs / 1000).toFixed(1)} s</span></header>
              {runResult.outputTruncated ? <div className="warning"><AlertTriangle size={15} /> The output was too long to keep in full. The command still ran until it finished or hit its time limit.</div> : null}
              {runResult.stdout || runResult.stderr ? (
                <details>
                  <summary data-help="Show what the command printed. Secrets in the output are hidden.">Command output</summary>
                  {runResult.stdout ? <pre>{runResult.stdout}</pre> : null}
                  {runResult.stderr ? <pre>{runResult.stderr}</pre> : null}
                </details>
              ) : null}
              <small className="muted">Limits: {runResult.limitsSummary}</small>
              {runResult.rollbackAvailable ? (
                confirmRollback ? (
                  <div className="rollback-confirm" role="group" aria-label="Undo last saved change" onKeyDown={rollbackConfirm.onConfirmKeyDown(cancelRollback, running)}>
                    <span>Put this file back to how it was before your last saved change? Anything the command itself changed stays as it is.</span>
                    <label><input type="checkbox" autoFocus checked={rollbackAcknowledged} onChange={(event) => setRollbackAcknowledged(event.target.checked)} disabled={running} /> I understand this replaces the current file</label>
                    <button type="button" data-help="Keep the file as it is. Nothing changes." onClick={cancelRollback} disabled={running}>Cancel</button>
                    <button type="button" className="primary-button" data-help="Replace this file with its previous version. The current version is saved first." onClick={() => void rollbackCorrection()} disabled={running || !rollbackAcknowledged}>
                      {runningId === "rollback" ? "Undoing…" : "Undo last saved change"}
                    </button>
                  </div>
                ) : (
                  <button type="button" ref={rollbackConfirm.triggerRef("rollback")} data-help="Put this file back to how it was before your last saved change. You confirm first." onClick={() => { setConfirmRollback(true); setRollbackAcknowledged(false); }} disabled={running}>
                    <RotateCcw size={15} /> Undo last saved change…
                  </button>
                )
              ) : <small>There's no earlier version of this file to go back to.</small>}
            </section>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
