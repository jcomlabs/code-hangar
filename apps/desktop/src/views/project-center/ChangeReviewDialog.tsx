import { AlertTriangle, CheckCircle2, FileDiff, FileText, GitBranch, ShieldCheck, X } from "lucide-react";
import { memo, useEffect, useState, type ReactNode } from "react";

import type { EditSnapshotComparison, FileEditPreview, SessionDiffHunk, SessionDiffLine } from "../../types";
import { useDialogFocusTrap } from "../../useDialogFocusTrap";

function lineNumber(line: SessionDiffLine) {
  if (line.kind === "added") return line.newLine ?? "";
  return line.oldLine ?? line.newLine ?? "";
}

export const LiteDiff = memo(function LiteDiff({
  hunks,
  addedLines,
  removedLines,
  truncated = false
}: {
  hunks: SessionDiffHunk[];
  addedLines: number;
  removedLines: number;
  truncated?: boolean;
}) {
  return (
    <section className="change-lite-diff" aria-label="Before and after line changes">
      <header>
        <strong><FileDiff size={16} /> Line changes</strong>
        <span className="change-diff-count added">+{addedLines}</span>
        <span className="change-diff-count removed">-{removedLines}</span>
      </header>
      {hunks.length === 0 ? <p className="muted">The text of every line stays the same.</p> : (
        <div className="change-diff-hunks">
          {hunks.map((hunk, hunkIndex) => (
            <div className="change-diff-hunk" key={`${hunk.header}-${hunkIndex}`}>
              <div className="change-diff-hunk-header">{hunk.header}</div>
              <pre>{hunk.lines.map((line, lineIndex) => (
                <span className={`change-diff-line ${line.kind}`} key={`${lineIndex}-${line.content}`}>
                  <b>{lineNumber(line)}</b>
                  <i>{line.kind === "added" ? "+" : line.kind === "removed" ? "-" : line.kind === "note" ? "!" : " "}</i>
                  <code>{line.content || " "}</code>
                </span>
              ))}</pre>
            </div>
          ))}
        </div>
      )}
      {truncated ? <small className="change-diff-truncated"><AlertTriangle size={13} /> More lines change than can be shown here.</small> : null}
    </section>
  );
});

export const ChangeReviewDialog = memo(function ChangeReviewDialog({
  preview,
  fileName,
  title = "Review this change",
  applyLabel = "Save this change",
  applying = false,
  additionalNotice,
  onClose,
  onApply
}: {
  preview: FileEditPreview;
  fileName: string;
  title?: string;
  applyLabel?: string;
  applying?: boolean;
  additionalNotice?: ReactNode;
  onClose: () => void;
  onApply: () => void | Promise<void>;
}) {
  const [confirmed, setConfirmed] = useState(false);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(() => { if (!applying) onClose(); });

  useEffect(() => {
    setConfirmed(false);
  }, [preview.afterHash]);

  // "not_checked": Git isn't looked at for files outside your projects, which is neutral, not a warning.
  const gitWarning = !new Set(["clean", "not_repository", "not_checked"]).has(preview.gitContext.state);
  return (
    <div ref={dialogRef} className="modal-overlay change-review-overlay" role="dialog" aria-modal="true" aria-label={title} onKeyDown={onDialogKeyDown}>
      <div className="modal change-review-dialog">
        <header className="change-review-heading">
          <div>
            <span>One file</span>
            <strong><FileDiff size={17} /> {title}</strong>
            <small>{fileName}</small>
          </div>
          <button className="icon-button" type="button" aria-label="Close without saving" data-help="Close this and go back to editing. Nothing is saved." onClick={onClose} disabled={applying}><X size={16} /></button>
        </header>

        <div className="change-review-facts">
          <div className={`change-review-fact ${preview.validation.status}`}>
            {preview.validation.status === "passed" ? <CheckCircle2 size={17} /> : preview.validation.status === "plain" ? <FileText size={17} /> : <AlertTriangle size={17} />}
            <span><strong>{preview.validation.label}</strong><small>{preview.validation.note}</small></span>
          </div>
          <div className={`change-review-fact git-${preview.gitContext.state}${gitWarning ? " warning" : ""}`}>
            <GitBranch size={17} />
            <span><strong>{preview.gitContext.label}</strong><small>{preview.gitContext.note}</small></span>
          </div>
          <div className="change-review-fact protected">
            <ShieldCheck size={17} />
            <span><strong>A previous version is saved first</strong><small>If the file changed after you started editing, nothing is written. No other file changes.</small></span>
          </div>
        </div>

        {additionalNotice}
        <LiteDiff hunks={preview.hunks} addedLines={preview.addedLines} removedLines={preview.removedLines} truncated={preview.diffTruncated} />

        <footer className="change-review-actions">
          <label>
            <input type="checkbox" checked={confirmed} onChange={(event) => setConfirmed(event.target.checked)} disabled={applying} />
            I've read the changes above and want to save them to this file
          </label>
          <div>
            <button data-dialog-initial-focus type="button" data-help="Go back to editing. Your unsaved changes are kept, and nothing is saved." onClick={onClose} disabled={applying}>Back to editing</button>
            <button type="button" className="primary-button" data-help="Save exactly the changes shown above. A previous version is saved first, so you can undo." onClick={() => void onApply()} disabled={!confirmed || applying}>
              {applying ? "Saving…" : applyLabel}
            </button>
          </div>
        </footer>
      </div>
    </div>
  );
});

export const VersionCompareDialog = memo(function VersionCompareDialog({
  comparison,
  versionLabel,
  restoring = false,
  returnFocus,
  onClose,
  onRestore
}: {
  comparison: EditSnapshotComparison;
  versionLabel: string;
  restoring?: boolean;
  returnFocus?: HTMLElement;
  onClose: () => void;
  onRestore?: () => void | Promise<void>;
}) {
  const [confirmed, setConfirmed] = useState(false);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(() => { if (!restoring) onClose(); }, returnFocus);

  useEffect(() => {
    setConfirmed(false);
  }, [comparison.snapshotId]);

  return (
    <div ref={dialogRef} className="modal-overlay change-review-overlay" role="dialog" aria-modal="true" aria-label={onRestore ? "Restore a previous version" : "Compare a previous version"} onKeyDown={onDialogKeyDown}>
      <div className="modal change-review-dialog version-compare-dialog">
        <header className="change-review-heading">
          <div>
            <span>{onRestore ? "Restore a previous version" : "Compare"}</span>
            <strong><FileDiff size={17} /> Compare with the file now</strong>
            <small>{versionLabel}</small>
          </div>
          <button className="icon-button" type="button" aria-label="Close the comparison" data-help="Close this comparison. Nothing changes." onClick={onClose} disabled={restoring}><X size={16} /></button>
        </header>
        {comparison.alreadyCurrent ? (
          <div className="change-review-fact passed"><CheckCircle2 size={17} /><span><strong>Same as the file now</strong><small>Restoring this version wouldn't change anything.</small></span></div>
        ) : (
          <div className="change-review-fact protected"><ShieldCheck size={17} /><span><strong>{onRestore ? "Check before you restore" : "Comparing changes nothing"}</strong><small>{onRestore ? "Green lines would come back and red lines would go. Nothing changes until you tick the box and press Restore this version. Restoring saves the current version first." : "Green lines are only in that version and red lines are only in the file now. This window can't restore anything; close it when you're done."}</small></span></div>
        )}
        <LiteDiff hunks={comparison.hunks} addedLines={comparison.addedLines} removedLines={comparison.removedLines} truncated={comparison.diffTruncated} />
        <footer className="change-review-actions compare-only">
          {onRestore && !comparison.alreadyCurrent ? (
            <label>
              <input type="checkbox" checked={confirmed} onChange={(event) => setConfirmed(event.target.checked)} disabled={restoring} />
              I've checked the comparison and want to replace the file with this version
            </label>
          ) : <span>Nothing has changed.</span>}
          {onRestore ? <button data-dialog-initial-focus type="button" data-help="Close this without restoring. Nothing changes." onClick={onClose} disabled={restoring}>Back</button> : null}
          <button
            type="button"
            className="primary-button"
            data-dialog-initial-focus={!onRestore ? true : undefined}
            data-help={onRestore ? "Replace the file with this version. The current version is saved first, so you can undo." : "Close this comparison. Nothing changes."}
            onClick={() => void (onRestore ? onRestore() : onClose())}
            disabled={restoring || (Boolean(onRestore) && (comparison.alreadyCurrent || !confirmed))}
          >
            {onRestore ? restoring ? "Restoring…" : "Restore this version" : "Done"}
          </button>
        </footer>
      </div>
    </div>
  );
});
