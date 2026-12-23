import { useEffect, useId, useState } from "react";
import type { ProjectRemovalSummary } from "../types";
import {
  NO_REMOVAL_NOTES,
  offersNotesChoice,
  removedNotesIntro,
  removedReviewLine
} from "../removalChoiceWords";
import type { RemovalNotesState } from "../removeProjectDialog";

/**
 * Counts a project's notes and comments for a removal dialog. Without a way to
 * ask (no project entry), there is nothing to count. Reads only.
 */
export function useRemovalNotesState(load: (() => Promise<ProjectRemovalSummary>) | null | undefined): RemovalNotesState {
  const [state, setState] = useState<RemovalNotesState>(load ? { status: "loading" } : NO_REMOVAL_NOTES);
  useEffect(() => {
    if (!load) {
      setState(NO_REMOVAL_NOTES);
      return;
    }
    let current = true;
    setState({ status: "loading" });
    load().then(
      (summary) => { if (current) setState({ status: "ready", summary }); },
      () => { if (current) setState({ status: "failed" }); }
    );
    return () => { current = false; };
  }, [load]);
  return state;
}

/**
 * The notes-and-comments part of removing a project from Code Hangar's list:
 * keep them (they come back when the same folder is added again) or delete
 * them. Its folder and files are never touched either way.
 */
export function RemovedNotesChoice({
  state,
  keepNotes,
  onChange
}: {
  state: RemovalNotesState;
  keepNotes: boolean;
  onChange: (keepNotes: boolean) => void;
}) {
  const name = useId();
  const offer = offersNotesChoice(state);
  const reviewLine = removedReviewLine(state);
  return (
    <fieldset className="removed-notes-choice" data-state={state.status}>
      <legend>Your notes and comments</legend>
      <p className="muted" role="status">{removedNotesIntro(state)}</p>
      {offer ? (
        <>
          <label className="toggle-row" data-help="Keeps them saved in Code Hangar, out of sight. When you add this same folder again, they come back on the same files.">
            <input type="radio" name={name} value="keep" checked={keepNotes} onChange={() => onChange(true)} />
            <span>
              <strong>Keep them</strong>
              <small>Hidden for now. They come back if you add this same folder again.</small>
            </span>
          </label>
          <label className="toggle-row" data-help="Erases them when you remove the project. Code Hangar can't bring them back.">
            <input type="radio" name={name} value="delete" checked={!keepNotes} onChange={() => onChange(false)} />
            <span>
              <strong>Delete them</strong>
              <small>Erased for good. Code Hangar can't bring them back.</small>
            </span>
          </label>
        </>
      ) : null}
      {reviewLine ? <p className="muted">{reviewLine}</p> : null}
    </fieldset>
  );
}
