import { useState } from "react";
import { AlertTriangle, X } from "lucide-react";
import { useDialogFocusTrap } from "../useDialogFocusTrap";

// Compile-time edition gate (same test as App.tsx), so the Local bundle does not
// even carry the Connector-only lines below.
const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";

export interface StartOverChoice {
  keepRecovery: boolean;
}

export interface StartOverSummaryInput {
  connectorBuild: boolean;
  projectCount: number;
  rootCount: number;
}

function plural(count: number, one: string, many: string) {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`;
}

/**
 * What the Recovery choice decides. Three things only Recovery can use:
 * its records of moved files, backups and past actions (in the data file),
 * the backups of AI app project lists (app-removal-backups) and the previous
 * versions of edited files (their records, and the saved copies in
 * edit-snapshots, plus viewer-versions for files edited in Viewer). Keep
 * Recovery carries all three across the restart;
 * previous versions link to their files again by path once the project is
 * back. Erase Recovery too erases all three, saved copies included. Both
 * folders hold only Code Hangar's own files, never project files. Drafts and
 * old copies of files edited in Viewer are kept either way: those files aren't in any project, so they don't belong to
 * Code Hangar.
 */
export const START_OVER_KEEP_RECOVERY_KEEPS = [
  "Files in your recovery folders stay restorable, and backups and past actions stay listed",
  "AI app project lists you can restore in Recovery",
  "Previous versions of files you edited. They show again once you add the project back, if the file hasn't moved",
  "Previous versions of files you edited in Viewer"
];

export const START_OVER_ERASE_RECOVERY_ERASES = [
  "Recovery's records. Files already in recovery folders stay on your drive, but Code Hangar can no longer restore them or delete them permanently",
  "Backups of AI app project lists, so those lists can no longer be restored",
  "Previous versions of files you edited, including their saved copies next to Code Hangar's data file",
  "Previous versions an older Code Hangar kept for files you edited in Viewer. Their drafts and old copies stay"
];

/**
 * Exactly what "Start over" erases and keeps. The whole data file is wiped at
 * the next launch; the Recovery choice decides only the three things listed
 * above. Everything else outside that file (your folders, recovery and backup
 * folders on your drives, preferences in this window's storage, keys in
 * Windows Credential Manager) is kept either way.
 */
export function startOverSummary({ connectorBuild: connectorRequested, projectCount, rootCount }: StartOverSummaryInput) {
  const connectorBuild = connectorFrontendBuild && connectorRequested;
  const listLine = rootCount > 0
    ? `Your list of ${plural(projectCount, "project", "projects")} (${plural(rootCount, "project folder", "project folders")})`
    : "Code Hangar's list of your projects";
  const erased = [
    listLine,
    "What Code Hangar read from them: sizes, links and the text saved for Search inside files",
    "Your notes and comments",
    "Review marks and the changes saved with them (Saved from earlier reviews)",
    "Recent file changes it noticed in your projects",
    "Recent and pinned items",
    "Project test commands you approved (you'll be asked again)",
    "The WSL search option",
    ...(connectorBuild
      ? [
        "Explain with AI and Second opinion settings",
        "Your personal glossary",
        "AI app connections, access keys for other AI tools and waiting requests. Connected apps stop working until you connect them again"
      ]
      : [])
  ];
  const kept = [
    "Your project folders and every file in them",
    "Files in the recovery and backup folders you chose on your drives",
    "Drafts and old copies of files you edited in Viewer. Those files aren't in your projects, so Code Hangar never erases what it keeps for them",
    "Appearance, startup and speed choices",
    ...(connectorBuild ? ["API keys saved in Windows Credential Manager (your AI service key and your Second opinion keys)"] : [])
  ];
  return {
    erased,
    kept,
    keepRecoveryKeeps: START_OVER_KEEP_RECOVERY_KEEPS,
    eraseRecoveryErases: START_OVER_ERASE_RECOVERY_ERASES
  };
}

export function StartOverDialog({
  connectorBuild,
  projectCount,
  rootCount,
  onCancel,
  onConfirm
}: StartOverSummaryInput & {
  onCancel: () => void;
  onConfirm: (choice: StartOverChoice) => void;
}) {
  const [keepRecovery, setKeepRecovery] = useState(true);
  const [acknowledged, setAcknowledged] = useState(false);
  const [busy, setBusy] = useState(false);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onCancel);
  const { erased, kept, keepRecoveryKeeps, eraseRecoveryErases } = startOverSummary({ connectorBuild, projectCount, rootCount });
  const choose = (next: boolean) => {
    // A new choice means a new consequence: ask for the acknowledgement again.
    if (next !== keepRecovery) setAcknowledged(false);
    setKeepRecovery(next);
  };

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={onCancel}>
      <div ref={dialogRef} className="command-dialog reset-all-dialog start-over-dialog" role="dialog" aria-modal="true" aria-label="Start over" onMouseDown={(event) => event.stopPropagation()} onKeyDown={onDialogKeyDown}>
        <header className="dialog-header">
          <div>
            <strong>Start over?</strong>
            <span>Code Hangar forgets every project and restarts with the example projects. Your project folders aren't touched.</span>
          </div>
          <button className="icon-button" type="button" onClick={onCancel} aria-label="Cancel" data-help="Close without changing anything.">
            <X size={16} />
          </button>
        </header>
        <div className="reset-all-body start-over-body">
          <fieldset className="start-over-choices">
            <legend>What happens to Recovery?</legend>
            <label className={`start-over-choice ${keepRecovery ? "active" : ""}`} data-help="Keeps what Recovery needs, so moved files, AI app project lists and previous versions can still be restored after the restart. Previous versions show again once you add their project back.">
              <input data-dialog-initial-focus type="radio" name="start-over-recovery" checked={keepRecovery} onChange={() => choose(true)} />
              <span>
                <strong>Keep Recovery</strong> <em>(recommended)</em>
                <small>Keeps:</small>
                <span className="start-over-choice-items" role="list" aria-label="What Keep Recovery keeps">
                  {keepRecoveryKeeps.map((line) => <span role="listitem" key={line}>{line}</span>)}
                </span>
              </span>
            </label>
            <label className={`start-over-choice caution ${keepRecovery ? "" : "active"}`} data-help="Erases Recovery too. Files already in recovery folders stay on your drive, but you'd have to handle them yourself.">
              <input type="radio" name="start-over-recovery" checked={!keepRecovery} onChange={() => choose(false)} />
              <span>
                <strong>Erase Recovery too</strong>
                <small>Also erases:</small>
                <span className="start-over-choice-items" role="list" aria-label="What Erase Recovery too also erases">
                  {eraseRecoveryErases.map((line) => <span role="listitem" key={line}>{line}</span>)}
                </span>
              </span>
            </label>
          </fieldset>
          <div className="start-over-columns">
            <section aria-label="Erased either way">
              <h4>Erased either way</h4>
              <ul className="start-over-list">
                {erased.map((line) => <li key={line}>{line}</li>)}
              </ul>
            </section>
            <section aria-label="Kept either way">
              <h4>Kept either way</h4>
              <ul className="start-over-list">
                {kept.map((line) => <li key={line}>{line}</li>)}
              </ul>
            </section>
          </div>
          <p className="reset-all-warning">
            <AlertTriangle size={18} />
            <span>Code Hangar restarts as soon as you confirm, and this can't be undone. Afterwards, add your projects again with Add projects.</span>
          </p>
          <label className="toggle-row" data-help="Confirms you understand what this erases. The button below stays off until you tick it.">
            <input type="checkbox" checked={acknowledged} onChange={(event) => setAcknowledged(event.target.checked)} />
            <span>{keepRecovery
              ? "I understand Code Hangar will forget my projects and restart."
              : "I understand Code Hangar can no longer restore files in recovery folders, AI app project lists or previous versions."}</span>
          </label>
        </div>
        <div className="reset-all-actions">
          <button type="button" className="secondary-button" onClick={onCancel} disabled={busy} data-help="Close without changing anything.">
            Cancel
          </button>
          <button
            type="button"
            className="danger-button"
            disabled={!acknowledged || busy}
            onClick={() => {
              setBusy(true);
              onConfirm({ keepRecovery });
            }}
            data-help={!acknowledged
              ? "Tick the box above first."
              : keepRecovery
                ? "Erases Code Hangar's list, keeps Recovery and restarts. Your project folders aren't touched."
                : "Erases Code Hangar's list and Recovery, then restarts. Your project folders and recovery folders stay on your drives."}
          >
            {busy ? "Restarting…" : "Erase and restart"}
          </button>
        </div>
      </div>
    </div>
  );
}
