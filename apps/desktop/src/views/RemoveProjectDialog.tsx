import { AlertTriangle, X } from "lucide-react";
import { useId, useState } from "react";
import type { ReactNode } from "react";
import type { ProjectRemovalSummary, ProjectSummary } from "../types";
import { effectiveListRemovalChoice, listRemovalAcknowledgement, removeProjectActionLabel } from "../removalChoiceWords";
import {
  projectRemovalAppNames,
  type RemovalNotesState,
  type RemoveProjectFilesAction,
  type RemoveProjectSelection
} from "../removeProjectDialog";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import { DialogCloseContext } from "./dialogCloseContext";
import { RemovedNotesChoice, useRemovalNotesState } from "./RemovedNotesChoice";

export function removeProjectContinueBlockReason(
  selection: RemoveProjectSelection,
  acknowledged: boolean,
  typedProjectName: string,
  projectName: string
): string | null {
  if (!selection.fromApps && !selection.fromHangar && !selection.fromDisk) return "Choose at least one option above.";
  if (!acknowledged) return "Check your choices, then tick I've checked the choices above.";
  if (selection.fromDisk && typedProjectName.trim() !== projectName.trim()) return `Type ${projectName} exactly, with the same capitalisation, to continue to Review & clean.`;
  return null;
}

/**
 * The extra wait when Remove from Code Hangar is ticked: the count must be in,
 * and anything erased for good must be named and ticked, as in the simple
 * Remove from Code Hangar dialog.
 */
export function removeProjectNotesBlockReason(
  fromHangar: boolean,
  notesState: RemovalNotesState,
  loss: string | null,
  lossAcknowledged: boolean
): string | null {
  if (!fromHangar) return null;
  if (notesState.status === "loading") return "Code Hangar is counting your notes and comments on it first.";
  if (loss !== null && !lossAcknowledged) return "Tick the box that names what is erased for good.";
  return null;
}

/**
 * The warning shown once "Also remove its files" is ticked, after "Next,
 * Review & clean": what happens to the files, and that the lists wait until
 * its folder is empty.
 */
export function removeProjectFilesWarning(projectName: string, filesAction: RemoveProjectFilesAction): string {
  const next = filesAction === "delete"
    ? "checks the project and asks how to delete its files: back up then delete, send them to the Recycle Bin, or delete them permanently."
    : "checks the project. You back it up, then confirm moving its files to a recovery folder.";
  return `${next} ${projectName} is removed from the lists you chose only after all its files are gone and its folder is empty. If some stay, it stays listed.`;
}

/** An optional slot renders only when the host passed something visible. */
function slotHasContent(node: ReactNode): boolean {
  return node !== null && node !== undefined && typeof node !== "boolean" && node !== "";
}

/**
 * "Also remove its files": move them to a recovery folder, or delete them. The
 * dialog changes no file either way; Review & clean asks for its own
 * confirmation with the exact count.
 */
export function RemoveProjectFilesChoice({
  value,
  onChange
}: {
  value: RemoveProjectFilesAction;
  onChange: (value: RemoveProjectFilesAction) => void;
}) {
  const name = useId();
  return (
    <fieldset className="removed-notes-choice remove-project-files-choice">
      <legend>What happens to its files</legend>
      <label className="toggle-row" data-help="Review & clean backs the files up, then moves them to a recovery folder you choose. You can restore them from Recovery.">
        <input type="radio" name={name} value="move" checked={value === "move"} onChange={() => onChange("move")} />
        <span>
          <strong>Move them to a recovery folder</strong>
          <small>Back up, then move. You can restore them from Recovery. They keep using space until you delete them permanently there.</small>
        </span>
      </label>
      <label className="toggle-row" data-help="Review & clean opens Delete… for the whole project, where you choose how to delete and confirm the exact number of files.">
        <input type="radio" name={name} value="delete" checked={value === "delete"} onChange={() => onChange("delete")} />
        <span>
          <strong>Delete them…</strong>
          <small>Choose how in Review &amp; clean: with a backup, to the Recycle Bin, or permanently. Private files stay unless you tick them; shared files always stay.</small>
        </span>
      </label>
    </fieldset>
  );
}

export function RemoveProjectDialog({
  project,
  loadNotesSummary,
  onCancel,
  onConfirm,
  secondOpinion
}: {
  project: ProjectSummary;
  /** Counts the project's notes and comments for the keep-or-delete choice. */
  loadNotesSummary?: () => Promise<ProjectRemovalSummary>;
  onCancel: () => void;
  onConfirm: (selection: RemoveProjectSelection) => void;
  /**
   * Optional advice about removing it from the AI apps' lists, shown while
   * Remove from AI apps is ticked (AI Connector only; the Local edition never
   * passes it). It only advises: every tick and the button never depend on it. A function
   * gets whether Code Hangar's own list is chosen too, so changing that is a new ask.
   */
  secondOpinion?: ReactNode | ((choice: { fromHangar: boolean }) => ReactNode);
}) {
  const removableApps = projectRemovalAppNames(project);
  const hasApp = removableApps.length > 0;
  const [fromApps, setFromApps] = useState(hasApp);
  const [fromHangar, setFromHangar] = useState(true);
  const [fromDisk, setFromDisk] = useState(false);
  // Move is preselected: it is the choice you can undo from Recovery.
  const [filesAction, setFilesAction] = useState<RemoveProjectFilesAction>("move");
  const [keepNotes, setKeepNotes] = useState(true);
  const [acknowledged, setAcknowledged] = useState(false);
  const [lossAcknowledged, setLossAcknowledged] = useState(false);
  const [typedProjectName, setTypedProjectName] = useState("");
  // Counted once per dialog: a new function from the parent must not restart it.
  const [loadNotes] = useState(() => loadNotesSummary ?? null);
  const notesState = useRemovalNotesState(loadNotes);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onCancel);
  // Nothing runs inside this dialog, so its close always closes it (dialogCloseContext).
  const closeFromSlot = () => { onCancel(); return true; };
  const selection: RemoveProjectSelection = {
    fromApps,
    fromHangar,
    fromDisk,
    ...(fromDisk ? { filesAction } : {}),
    ...(fromHangar ? { notes: effectiveListRemovalChoice(notesState, keepNotes) } : {})
  };
  const deletingFiles = fromDisk && filesAction === "delete";
  const slotContent = typeof secondOpinion === "function" ? secondOpinion({ fromHangar }) : secondOpinion;
  // What leaving Code Hangar's list erases for good, named in its own checkbox.
  const loss = fromHangar ? listRemovalAcknowledgement(notesState, keepNotes, { filesStay: !fromDisk }) : null;
  // The notes choice needs its count, and any loss its tick, before the list removal can be confirmed.
  const blockedReason = removeProjectContinueBlockReason(selection, acknowledged, typedProjectName, project.name)
    ?? removeProjectNotesBlockReason(fromHangar, notesState, loss, lossAcknowledged);
  const continueHelp = blockedReason ?? (fromDisk
    ? "Opens Review & clean. Nothing changes in your AI apps, in Code Hangar or in the project folder at this step."
    : "Removes it from the lists you chose. Your files stay where they are.");
  const chooseFilesAction = (next: RemoveProjectFilesAction) => {
    setFilesAction(next);
    setAcknowledged(false);
    setTypedProjectName("");
  };

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={onCancel}>
      <div ref={dialogRef} className="command-dialog reset-all-dialog" role="dialog" aria-modal="true" aria-labelledby="remove-project-title" aria-describedby="remove-project-description" onMouseDown={(event) => event.stopPropagation()} onKeyDown={onDialogKeyDown}>
        <header className="dialog-header">
          <div>
            <strong id="remove-project-title">Remove {project.name}</strong>
            <span id="remove-project-description">Choose where to remove it from. Nothing changes until you press the button below.</span>
          </div>
          <button className="icon-button" type="button" onClick={onCancel} aria-label="Cancel" data-help="Close without changing anything."><X size={16} /></button>
        </header>
        <div className="reset-all-body">
          <p className="muted help-copy" data-help="The project folder these choices are about.">{project.path}</p>
          {fromDisk ? (
            <p className="reset-all-warning">
              <AlertTriangle size={18} />
              <span>Next, <strong>Review &amp; clean</strong> {removeProjectFilesWarning(project.name, filesAction)}</span>
            </p>
          ) : null}
          <label className="toggle-row" data-help={hasApp ? `Removes ${project.name} from the project lists of ${removableApps.join(", ")}. Code Hangar backs up each entry first. Other apps aren't changed.` : "Code Hangar can remove projects only from some AI apps, and none of them lists this project. You can still use the other options."}>
            <input type="checkbox" checked={fromApps} disabled={!hasApp} aria-describedby="remove-project-app-support" onChange={(event) => { setFromApps(event.target.checked); setAcknowledged(false); }} />
            <span>
              <strong>Remove from AI apps</strong>
              <small id="remove-project-app-support">{hasApp ? `${removableApps.join(", ")}. Each entry is backed up first, so you can restore it from Recovery.` : "Code Hangar found no AI app it can remove this project from."}</small>
            </span>
          </label>
          {fromApps && slotHasContent(slotContent) ? (
            <div className="remove-project-second-opinion"><DialogCloseContext.Provider value={closeFromSlot}>{slotContent}</DialogCloseContext.Provider></div>
          ) : null}
          <label className="toggle-row" data-help={fromDisk ? "After all its files are gone and its folder is empty, Code Hangar forgets this project. Until then it stays listed." : "Code Hangar forgets this project. Its files stay where they are, and you can add it again later with Add projects."}>
            <input type="checkbox" checked={fromHangar} onChange={(event) => { setFromHangar(event.target.checked); setAcknowledged(false); setLossAcknowledged(false); }} />
            <span>
              <strong>Remove from Code Hangar</strong>
              <small>{fromDisk ? "After all its files are gone and its folder is empty. If some stay, it stays listed." : "Code Hangar forgets it. Your files stay where they are."}</small>
            </span>
          </label>
          {fromHangar ? (
            <RemovedNotesChoice
              state={notesState}
              keepNotes={keepNotes}
              onChange={(value) => { setKeepNotes(value); setAcknowledged(false); setLossAcknowledged(false); }}
            />
          ) : null}
          {loss ? (
            <label className="confirm-action-acknowledge" data-help={fromDisk ? "Confirms you know what is erased for good when it leaves Code Hangar's list, after its files are gone." : "Confirms you know what is erased for good. Your folder and files are never touched."}>
              <input type="checkbox" checked={lossAcknowledged} onChange={(event) => setLossAcknowledged(event.target.checked)} />
              <span>{loss}</span>
            </label>
          ) : null}
          <label className="toggle-row" data-help="Opens Review & clean for the whole project, where you move its files to a recovery folder or delete them, and confirm there. This dialog doesn't change any files.">
            <input type="checkbox" checked={fromDisk} onChange={(event) => { setFromDisk(event.target.checked); setAcknowledged(false); setLossAcknowledged(false); setTypedProjectName(""); }} />
            <span>
              <strong>Also remove its files</strong>
              <small>Move them to a recovery folder, or delete them. You choose and confirm in Review &amp; clean.</small>
            </span>
          </label>
          {fromDisk ? <RemoveProjectFilesChoice value={filesAction} onChange={chooseFilesAction} /> : null}
          <label className="toggle-row remove-project-acknowledge" data-help="Confirms you checked the choices above. Changing a choice clears this tick so you can check again.">
            <input type="checkbox" checked={acknowledged} onChange={(event) => setAcknowledged(event.target.checked)} />
            <span>
              <strong>I've checked the choices above</strong>
              <small>{fromDisk ? "Continuing opens Review & clean. The lists stay as they are until its files are gone." : "Continuing removes it from the lists you chose. Your files stay where they are."}</small>
            </span>
          </label>
          {fromDisk ? (
            <label className="change-access-name remove-project-name-check" data-help={`Type ${project.name} exactly, with the same capitalisation. Continuing opens Review & clean; nothing is moved or deleted here.`}>
              Type <strong>{project.name}</strong> to confirm you want to {deletingFiles ? "delete" : "move"} its files
              <input value={typedProjectName} onChange={(event) => setTypedProjectName(event.target.value)} autoComplete="off" spellCheck={false} />
            </label>
          ) : null}
          <p id="remove-project-continue-help" className="muted" role="status">{continueHelp}</p>
        </div>
        <div className="reset-all-actions">
          <button data-dialog-initial-focus type="button" className="secondary-button" onClick={onCancel} data-help="Close this dialog. Nothing is removed and no file changes.">Cancel</button>
          <button type="button" className={fromDisk ? "danger-button" : "primary-button"} disabled={blockedReason !== null} aria-describedby="remove-project-continue-help" onClick={() => onConfirm(selection)} data-help={continueHelp}>
            {removeProjectActionLabel(selection)}
          </button>
        </div>
      </div>
    </div>
  );
}
