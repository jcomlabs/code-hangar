// Recovery › Backups › Delete backup… . Loaded on
// demand, so neither edition's main bundle carries it.

// Two steps: the check reads what deleting this backup would mean (nothing
// changes), then the delete runs only after the person confirms, with a fresh
// one-use permission and the digest of exactly the facts shown. The check
// proves other copies in full before showing the only-copy groups. If any
// fact changes before delete, the dialog rereads it and clears the tick.

import { AlertTriangle, X } from "lucide-react";
import { useEffect, useState } from "react";

import { api } from "../api";
import { backendErrorParagraph, backendErrorText } from "../backendMessage";
import type { BackupDeleteFacts, BackupDeleteSummary, MutationActivityBackup } from "../types";
import { displayLocalPath, formatBytes } from "../ui";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import "./delete-files.css";

/** Delete backup says in plain sight that it can't be undone (the Windows question says it too). */
export const BACKUP_DELETE_PERMANENT_LINE = "This permanently deletes these backup copies. Code Hangar can't get them back.";

/** What Forget this backup means, shown next to its button. */
export const FORGET_BACKUP_LINE = "Forgetting stops Code Hangar protecting the files in this folder, so a later cleanup could delete them. Nothing is deleted now.";

function files(count: number) {
  return `${count.toLocaleString()} file${count === 1 ? "" : "s"}`;
}

/** "This backup is the only copy of 12 files you deleted from Payments API. After this they can't be recovered." */
export function onlyCopySentence(group: Pick<BackupDeleteFacts["onlyCopy"][number], "name" | "files" | "unverifiedDeletedVersions" | "recycledFiles">, folderMissing = false): string {
  const recycled = group.recycledFiles ?? 0;
  if (recycled > 0) {
    // Sent to the Recycle Bin: Code Hangar can't see whether it was emptied since.
    const rest = onlyCopySentence({ ...group, files: group.files - recycled, recycledFiles: 0 }, folderMissing);
    const binned = `You sent ${files(recycled)} from ${group.name} to the Recycle Bin. If you have emptied it since, this backup holds the last copy.`;
    return group.files - recycled > 0 ? `${rest} ${binned}` : binned;
  }
  const uncertain = group.unverifiedDeletedVersions ?? 0;
  if (uncertain > 0) {
    const confirmed = group.files - uncertain;
    const known = confirmed > 0 ? `This backup is the only copy of ${files(confirmed)} you deleted from ${group.name}. ` : "";
    const origin = confirmed > 0 ? " in the same folder" : ` in ${group.name}`;
    return `${known}For ${files(uncertain)}${origin}, older records give the path but do not identify the deleted version. This backup may hold the last copy of ${uncertain === 1 ? "that version" : "those versions"}.`;
  }
  if (folderMissing) {
    const them = group.files === 1 ? "it" : "them";
    return `Code Hangar's records say this backup is the only copy of ${files(group.files)} you deleted from ${group.name}. After this Code Hangar can't put ${them} back.`;
  }
  const they = group.files === 1 ? "it can't" : "they can't";
  return `This backup is the only copy of ${files(group.files)} you deleted from ${group.name}. After this ${they} be recovered.`;
}

/** Why an older backup's copy of some of those files doesn't count. */
export function unverifiableCopiesSentence(count: number): string {
  const which = count === 1 ? "1 of these files" : `${count.toLocaleString()} of these files`;
  return `Another backup also has ${which}, but an older version of Code Hangar made it and didn't record enough to check its copy. It can't be verified, so it doesn't count.`;
}

/** A changed full-proof result needs fresh facts and a new acknowledgement. */
export function backupDeleteFactsChanged(error: unknown): boolean {
  return backendErrorText(error).startsWith("Recovery changed since you opened this, so nothing was deleted.");
}

/** The first line of the dialog: what is in the backup, or why nothing is. */
export function backupFactsLine(facts: Pick<BackupDeleteFacts, "alreadyGone" | "folderMissing" | "unfinished" | "files" | "bytes" | "folder">): string {
  const folder = displayLocalPath(facts.folder);
  if (facts.folderMissing) {
    return `Code Hangar can't find this folder: ${folder}. If you moved or renamed it, its copies are still there and Code Hangar won't look for them. Deleting removes this backup from Recovery.`;
  }
  if (facts.alreadyGone && facts.unfinished) {
    return "An earlier delete of this backup removed its copies and its list of files but didn't finish. Deleting again removes the empty folders it left and removes it from Recovery.";
  }
  if (facts.alreadyGone) return "Its folder and list of files are already gone. Deleting removes it from Recovery.";
  return `${files(facts.files)} · ${formatBytes(facts.bytes)} in ${folder}.`;
}

/** The line shown after "Forget this backup" (CV-5): nothing was deleted. */
export function backupForgottenLine(folder: string): string {
  return `Code Hangar no longer protects the files in ${displayLocalPath(folder)}. Nothing was deleted.`;
}

/** The line shown after a delete, for the status bar and the dialog. */
export function backupDeleteResultLine(summary: BackupDeleteSummary): string {
  const folder = displayLocalPath(summary.folder);
  if (summary.complete) {
    const freed = summary.deletedBytes > 0 ? ` and freed ${formatBytes(summary.deletedBytes)}` : "";
    const deleted = summary.deletedFiles > 0 ? `Deleted the backup in ${folder}: ${files(summary.deletedFiles)}${freed}.` : `Removed the backup in ${folder} from Recovery: its files were already gone.`;
    const stays = !summary.folderRemoved && summary.deletedFiles > 0 ? " The folder stays because it holds other files." : "";
    return `${deleted}${stays} Your project files weren't touched.`;
  }
  return `Deleted ${files(summary.deletedFiles)} from the backup in ${folder}. ${files(summary.kept.length)} stayed, so the backup stays in Recovery. Your project files weren't touched.`;
}

export function DeleteBackupDialog({
  backup,
  initialFacts = null,
  onClose,
  onDeleted,
  onForgotten
}: {
  backup: MutationActivityBackup;
  /** Facts already read (tests and previews); otherwise the dialog checks on open. */
  initialFacts?: BackupDeleteFacts | null;
  onClose: () => void;
  /** Called after the delete ran, with the result line for the status bar. */
  onDeleted: (summary: BackupDeleteSummary, line: string) => void | Promise<void>;
  /** Called after "Forget this backup", with the line for the status bar. */
  onForgotten?: (line: string) => void | Promise<void>;
}) {
  const [facts, setFacts] = useState<BackupDeleteFacts | null>(initialFacts);
  const [error, setError] = useState<string | null>(null);
  const [acknowledged, setAcknowledged] = useState(false);
  const [running, setRunning] = useState(false);
  const [checkingAgain, setCheckingAgain] = useState(false);
  const [result, setResult] = useState<BackupDeleteSummary | null>(null);
  const [forgotLine, setForgotLine] = useState<string | null>(null);
  const close = () => {
    if (!running) onClose();
  };
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(close);

  useEffect(() => {
    if (initialFacts) return;
    let stopped = false;
    api.mutationDeleteBackupCheck(backup.id).then(
      (next) => {
        if (!stopped) setFacts(next);
      },
      (reason: unknown) => {
        if (!stopped) setError(backendErrorParagraph(reason, "check this backup", { unchanged: "Nothing was deleted." }));
      }
    );
    return () => {
      stopped = true;
    };
  }, [backup.id, initialFacts]);

  const onlyCopyFiles = facts?.onlyCopyFiles ?? 0;
  const needsTick = Boolean(facts && onlyCopyFiles > 0);
  const blocker = facts?.blocker ?? null;
  const finished = result !== null || forgotLine !== null;
  const disabled = running || checkingAgain || !facts || Boolean(blocker) || (needsTick && !acknowledged) || finished;
  const canForget = Boolean(facts?.canForget) && !finished;
  // DV-2: forgetting a backup that is the only copy of files you deleted needs the same tick.
  const forgetNeedsTick = canForget && onlyCopyFiles > 0;
  const forgetDisabled = running || checkingAgain || (forgetNeedsTick && !acknowledged);

  const checkAgain = async (): Promise<boolean> => {
    setCheckingAgain(true);
    setError(null);
    try {
      const updated = await api.mutationDeleteBackupCheck(backup.id);
      setFacts(updated);
      setAcknowledged(false);
      return true;
    } catch (checkError) {
      setError(backendErrorParagraph(checkError, "check this backup again", { unchanged: "Nothing was deleted." }));
      return false;
    } finally {
      setCheckingAgain(false);
    }
  };

  const runDelete = async () => {
    if (disabled || !facts) return;
    setRunning(true);
    setError(null);
    try {
      const permission = await api.mutationTokenIssue("enter_mutation_mode");
      // The tick is for the shown groups and count; the digest binds them.
      const summary = await api.mutationDeleteBackupStart(facts.backupId, facts.digest, acknowledged ? onlyCopyFiles : 0, permission.token);
      setResult(summary);
      await onDeleted(summary, backupDeleteResultLine(summary));
    } catch (reason) {
      if (backupDeleteFactsChanged(reason)) {
        setAcknowledged(false);
        setFacts(null);
        if (await checkAgain()) {
          setError("Recovery changed before deletion. Review the updated folders and confirm again. Nothing was deleted.");
        }
        return;
      }
      setError(backendErrorParagraph(reason, "delete this backup"));
    } finally {
      setRunning(false);
    }
  };

  // Only for a backup whose list of files is gone: Windows asks first, and nothing is deleted.
  const runForget = async () => {
    if (!facts || !canForget || forgetDisabled) return;
    setRunning(true);
    setError(null);
    try {
      const forgotten = await api.mutationDeleteBackupForget(facts.backupId, facts.digest, forgetNeedsTick && acknowledged ? onlyCopyFiles : 0);
      const line = backupForgottenLine(forgotten.folder);
      setForgotLine(line);
      await onForgotten?.(line);
    } catch (reason) {
      const message = backendErrorParagraph(reason, "forget this backup", { unchanged: "Nothing changed." });
      // A refusal because the backup changed would repeat for ever with the facts
      // shown: read them again, as Delete does, and keep the reason on screen.
      if (/changed since you opened/i.test(reason instanceof Error ? reason.message : String(reason))) {
        setAcknowledged(false);
        if (!(await checkAgain())) return;
      }
      setError(message);
    } finally {
      setRunning(false);
    }
  };

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={close}>
      <div
        ref={dialogRef}
        className="command-dialog reset-all-dialog delete-backup-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="delete-backup-title"
        aria-describedby="delete-backup-folder"
        aria-busy={running || checkingAgain || (!facts && !error)}
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onDialogKeyDown}
      >
        <header className="dialog-header">
          <div>
            <strong id="delete-backup-title">Delete this backup?</strong>
            <span id="delete-backup-folder">{displayLocalPath(backup.destination)}</span>
          </div>
          {!running ? (
            <button className="icon-button" type="button" onClick={close} aria-label="Cancel" data-help="Close without deleting anything.">
              <X size={16} />
            </button>
          ) : null}
        </header>
        <div className="reset-all-body">
          {!facts && !error ? <p role="status">Checking this backup and any other copies… Nothing changes.</p> : null}
          {facts && !finished ? (
            <>
              <p>{backupFactsLine(facts)}</p>
              {facts.unfinished && !facts.alreadyGone ? <p>An earlier delete of this backup didn&apos;t finish. Deleting again finishes it.</p> : null}
              {!facts.alreadyGone ? (
                <p className="muted">Code Hangar deletes only the copies this backup made, as its list of files records them. Anything else in the folder stays, and your project files aren&apos;t touched.</p>
              ) : null}
              {!facts.alreadyGone && !facts.folderMissing && !blocker ? <p>{BACKUP_DELETE_PERMANENT_LINE}</p> : null}
              {blocker ? (
                <p className="reset-all-warning" role="alert">
                  <AlertTriangle size={18} />
                  <span>{blocker.message}</span>
                </p>
              ) : null}
              {!blocker && needsTick ? (
                <div className="delete-files-danger">
                  {facts.onlyCopy.map((group) => (
                    <p key={group.folder}>
                      {onlyCopySentence(group, Boolean(facts.folderMissing))}<br />
                      <code>{displayLocalPath(group.folder)}</code>
                    </p>
                  ))}
                  {facts.unverifiableOtherCopies ? <p className="muted">{unverifiableCopiesSentence(facts.unverifiableOtherCopies)}</p> : null}
                  <label className="confirm-action-acknowledge" data-help="Required when this backup is the only copy of files you deleted.">
                    <input type="checkbox" checked={acknowledged} disabled={running} onChange={(event) => setAcknowledged(event.target.checked)} />
                    <span>{facts.unverifiedDeletedVersions
                      ? "I understand that deleting this backup can permanently remove the last copies of these files."
                      : <>I understand {onlyCopyFiles === 1 ? "this file" : `these ${onlyCopyFiles.toLocaleString()} files`} can&apos;t be recovered after this</>}</span>
                  </label>
                </div>
              ) : null}
              {blocker && forgetNeedsTick ? (
                <div className="delete-files-danger">
                  {facts.onlyCopy.map((group) => (
                    <p key={group.folder}>
                      {onlyCopySentence(group, true)}<br />
                      <code>{displayLocalPath(group.folder)}</code>
                    </p>
                  ))}
                  <label className="confirm-action-acknowledge" data-help="Required to forget a backup that is the only copy of files you deleted.">
                    <input type="checkbox" checked={acknowledged} disabled={running} onChange={(event) => setAcknowledged(event.target.checked)} />
                    <span>I understand Code Hangar can&apos;t put {onlyCopyFiles === 1 ? "this file" : `these ${onlyCopyFiles.toLocaleString()} files`} back after I forget this backup</span>
                  </label>
                </div>
              ) : null}
              {!blocker && !needsTick && !facts.alreadyGone ? (
                <p className="muted">No file you deleted has this backup as its only copy.</p>
              ) : null}
              {canForget && !running ? <p>{FORGET_BACKUP_LINE}</p> : null}
            </>
          ) : null}
          {result ? <p role="status">{backupDeleteResultLine(result)}</p> : null}
          {forgotLine ? <p role="status">{forgotLine}</p> : null}
          {result && result.kept.length > 0 ? (
            <ul className="delete-files-links-list" aria-label="Copies that stayed">
              {result.kept.slice(0, 50).map((kept) => (
                <li key={kept.path}><code>{displayLocalPath(kept.path)}</code> · {kept.reason}</li>
              ))}
              {result.kept.length > 50 ? <li className="muted">…and {(result.kept.length - 50).toLocaleString()} more</li> : null}
            </ul>
          ) : null}
          {error ? (
            <p className="reset-all-warning" role="alert">
              <AlertTriangle size={18} />
              <span>{error}</span>
              {!facts && !running && !checkingAgain ? (
                <button type="button" className="inline-link" data-help="Reads the backup and other copies again. Checking deletes nothing." onClick={() => void checkAgain()}>Check again</button>
              ) : null}
            </p>
          ) : null}
        </div>
        <div className="reset-all-actions">
          {finished ? (
            <button type="button" className="secondary-button" data-dialog-initial-focus onClick={onClose}>Close</button>
          ) : (
            <>
              {canForget && !running ? (
                <button
                  type="button"
                  className="secondary-button"
                  disabled={forgetDisabled}
                  data-help={forgetNeedsTick && !acknowledged ? "Tick the box first." : "Stops Code Hangar protecting the files in this folder. Deletes nothing. Windows asks you first."}
                  onClick={() => void runForget()}
                >
                  Forget this backup…
                </button>
              ) : null}
              {!running ? (
                <button type="button" className="secondary-button" data-dialog-initial-focus data-help="Close this dialog. Nothing is deleted." onClick={close}>
                  Cancel
                </button>
              ) : null}
              <button
                type="button"
                className="danger-button"
                disabled={disabled}
                data-help={blocker?.message ?? (needsTick && !acknowledged ? "Tick the box first." : "Deletes this backup's copies. This can't be undone.")}
                onClick={() => void runDelete()}
              >
                {running ? "Deleting…" : "Delete backup"}
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

export default DeleteBackupDialog;
