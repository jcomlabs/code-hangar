import { Copy, FileText, X } from "lucide-react";
import type { FileDraft } from "../fileDrafts";
import { draftLocation, fileDraftKey } from "../fileDrafts";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import type { ValueDraftSummary } from "../valueDrafts";
import type { ProjectSummary } from "../types";

export function UnsavedDraftsDialog({ drafts, valueDrafts, projects = [], onClose, onOpen, onDiscard, onCopy, onOpenValues, onDiscardValues }: {
  drafts: readonly FileDraft[];
  valueDrafts: readonly ValueDraftSummary[];
  projects?: readonly Pick<ProjectSummary, "id" | "name" | "path">[];
  onClose: () => void;
  onOpen: (draft: FileDraft) => void;
  onDiscard: (draft: FileDraft) => void;
  onCopy: (draft: FileDraft) => void;
  onOpenValues: (draft: ValueDraftSummary) => void;
  onDiscardValues: (draft: ValueDraftSummary) => void;
}) {
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onClose);
  return <div className="dialog-backdrop" role="presentation" onMouseDown={(event) => {
    if (event.target === event.currentTarget) onClose();
  }}>
    <div ref={dialogRef} className="dialog unsaved-drafts-dialog" role="dialog" aria-modal="true"
      aria-labelledby="unsaved-drafts-title" aria-describedby="unsaved-drafts-description" onKeyDown={onDialogKeyDown}>
      <div className="dialog-heading">
        <h2 id="unsaved-drafts-title">Unsaved changes</h2>
        <button className="icon-button" type="button" aria-label="Close this list" onClick={onClose} data-help="Close this list. Your unsaved changes stay; nothing is saved or thrown away."><X size={18} aria-hidden="true" /></button>
      </div>
      <p id="unsaved-drafts-description">These edits aren't saved to your files yet. They stay while you move around Code Hangar. Open one to review and save it. If you close Code Hangar, it asks before throwing them away.</p>
      {drafts.length === 0 && valueDrafts.length === 0 ? <p role="status">No unsaved changes left.</p> : null}
      <ul className="unsaved-drafts-list">
        {drafts.map((draft) => {
          const location = draftLocation(draft, projects.find((project) => project.id === draft.projectId));
          return <li key={fileDraftKey(draft.projectId, draft.nodeId)}>
          <button type="button" className="secondary-button draft-open" onClick={() => onOpen(draft)} aria-label={`Open unsaved text: ${location.title}`}
            data-help={`Open ${location.title} again to keep editing. If editing is off for its project, turn it on first.`}>
            <FileText size={16} aria-hidden="true" /><span className="draft-context">{draft.displayName}<small>{location.projectLabel}</small><small>{location.pathLabel}</small></span>
          </button>
          <button type="button" className="secondary-button" onClick={() => onCopy(draft)}
            aria-label={`Copy unsaved text of ${location.title}`} data-help={`Copy all the unsaved text of ${location.title}. This works even if the original file is gone.`}><Copy size={16} aria-hidden="true" /> Copy text</button>
          <button type="button" className="secondary-button" onClick={() => onDiscard(draft)} aria-label={`Discard unsaved text: ${location.title}`} data-help={`Asks before throwing away the unsaved text of ${location.title}. The file itself doesn't change.`}>Discard</button>
        </li>;
        })}
        {valueDrafts.map((draft) => {
          const location = draftLocation(draft, projects.find((project) => project.id === draft.projectId));
          return <li key={`values:${fileDraftKey(draft.projectId, draft.nodeId)}`}>
          <button type="button" className="secondary-button draft-open" onClick={() => onOpenValues(draft)} aria-label={`Open unsaved values: ${location.title}, ${draft.draftCount} unsaved, ${draft.conflictCount} to check`}
            data-help={`Open the values of ${location.title} again to keep editing. If editing is off for its project, turn it on first. Changes to check stay visible so you can compare them.`}>
            <FileText size={16} aria-hidden="true" /><span className="draft-context">{draft.displayName}<small>{location.projectLabel}</small><small>{location.pathLabel}</small><small>{draft.draftCount} unsaved {draft.draftCount === 1 ? "value" : "values"}{draft.conflictCount > 0 ? ` · ${draft.conflictCount} to check` : ""}</small></span>
          </button>
          <button type="button" className="secondary-button" onClick={() => onDiscardValues(draft)} aria-label={`Discard values for ${location.title}`} data-help={`Asks before throwing away the ${draft.draftCount} unsaved values in ${location.title}, including changes to check. The file itself doesn't change.`}>Discard values</button>
        </li>;
        })}
      </ul>
      <div className="dialog-actions"><button type="button" data-dialog-initial-focus className="primary-button" onClick={onClose} data-help="Go back to Code Hangar. Your unsaved changes stay until you save or discard them.">Keep working</button></div>
    </div>
  </div>;
}
