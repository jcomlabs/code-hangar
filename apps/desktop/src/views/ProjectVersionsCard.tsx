import { Trash2 } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";

import { api as defaultApi } from "../api";
import type { ProjectVersionsCleanup, ProjectVersionsEntry, ProjectVersionsSummary } from "../types";
import { formatBytes } from "../ui";
import { focusIfFocusLost, useInlineConfirmFocus } from "../useInlineConfirmFocus";
import "./standalone.css";

export const PROJECT_VERSIONS_CARD_TITLE = "Previous versions of project files";

/** The ages offered by "Delete versions older than". */
export const PROJECT_VERSIONS_AGES: ReadonlyArray<{ days: number; label: string }> = [
  { days: 30, label: "30 days" },
  { days: 90, label: "90 days" },
  { days: 180, label: "6 months" },
  { days: 365, label: "1 year" }
];

type ProjectVersionsApi = {
  projectVersionsSummary: () => Promise<ProjectVersionsSummary>;
  deleteProjectVersions: (projectId: number | null, olderThanDays: number | null) => Promise<ProjectVersionsCleanup>;
};

function count(value: number, one: string, many: string): string {
  return `${value.toLocaleString()} ${value === 1 ? one : many}`;
}

export function projectVersionsCardLine(summary: Pick<ProjectVersionsSummary, "files" | "versions" | "bytes">): string {
  return `${count(summary.files, "file", "files")} · ${count(summary.versions, "version", "versions")} · ${formatBytes(summary.bytes)}. Code Hangar keeps a copy of a project file each time you save a change to it, so you can go back. It keeps them all, with no limit, in its data folder.`;
}

export function projectVersionsBusyLine(summary: Pick<ProjectVersionsSummary, "filesOverHint" | "hintAt">): string | null {
  if (summary.filesOverHint <= 0) return null;
  return `${count(summary.filesOverHint, "file has", "files have")} more than ${summary.hintAt} previous versions. You can delete older ones below.`;
}

export function projectVersionsProjectLine(entry: Pick<ProjectVersionsEntry, "files" | "versions" | "bytes">): string {
  return `${count(entry.versions, "version", "versions")} of ${count(entry.files, "file", "files")} · ${formatBytes(entry.bytes)}`;
}

/** What the confirmation asks. `projectName` null means every project. */
export function projectVersionsDeleteQuestion(projectName: string | null, olderThanDays: number | null, versions?: number): string {
  const where = projectName ? `of ${projectName}` : "in all your projects";
  const age = PROJECT_VERSIONS_AGES.find((option) => option.days === olderThanDays)?.label ?? (olderThanDays ? `${olderThanDays} days` : null);
  const what = age
    ? `Delete previous versions ${where} saved more than ${age} ago?`
    : `Delete all ${versions != null ? `${versions.toLocaleString()} ` : ""}previous versions ${where}?`;
  return `${what} This can't be undone. Your project files stay as they are, and newer versions are kept.`;
}

export function projectVersionsResultLine(result: ProjectVersionsCleanup): string {
  return result.removedBytes > 0 ? `${result.message} Freed about ${formatBytes(result.removedBytes)}.` : result.message;
}

const ALL_PROJECTS = "all";
const ALL_AGES = "all";

/**
 * Settings › Project folders: the previous versions Code Hangar keeps of
 * project files you edited (no limit), how
 * much space they use, and deleting older ones. Hidden when there are none.
 */
export function ProjectVersionsCard({
  api = defaultApi,
  initialSummary,
  initialConfirming = false
}: {
  api?: ProjectVersionsApi;
  initialSummary?: ProjectVersionsSummary | null;
  /** For tests and first paint: render with the delete confirmation open. */
  initialConfirming?: boolean;
}) {
  const [summary, setSummary] = useState<ProjectVersionsSummary | null>(initialSummary ?? null);
  const [project, setProject] = useState<string>(ALL_PROJECTS);
  const [age, setAge] = useState<string>(String(PROJECT_VERSIONS_AGES[1].days));
  const [confirming, setConfirming] = useState(initialConfirming);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  // Keyboard focus (UI-7): Cancel or Escape goes back to Delete versions…; after
  // a delete, focus goes to the result message. These hooks sit above the early return.
  const statusRef = useRef<HTMLParagraphElement>(null);
  // The lone result left when a delete empties the card takes lost focus; a
  // message from a failed first count never does.
  const deletedRef = useRef(false);
  const focusLoneResult = useCallback((node: HTMLParagraphElement | null) => {
    if (!node || !deletedRef.current) return;
    deletedRef.current = false;
    focusIfFocusLost(node);
  }, []);
  const questionId = useId();
  const { triggerRef, markCancelled, onConfirmKeyDown } = useInlineConfirmFocus(confirming ? "delete" : null, () => [statusRef.current]);
  const cancelDelete = () => {
    markCancelled();
    setConfirming(false);
  };

  const load = useCallback(() => {
    api.projectVersionsSummary()
      .then((next) => setSummary(next))
      .catch((failure) => setStatus(`Couldn't count previous versions: ${failure instanceof Error ? failure.message : String(failure)}`));
  }, [api]);

  useEffect(() => {
    if (initialSummary !== undefined) return;
    load();
  }, [initialSummary, load]);

  if (!summary || summary.versions === 0) {
    return status ? <p ref={focusLoneResult} className="muted" role="status" tabIndex={-1}>{status}</p> : null;
  }

  const chosenProject = project === ALL_PROJECTS ? null : summary.projects.find((entry) => String(entry.projectId) === project) ?? null;
  // "All ages" deletes every version, so it is offered for one project only.
  const olderThanDays = age === ALL_AGES && chosenProject ? null : Number(age === ALL_AGES ? PROJECT_VERSIONS_AGES[1].days : age);
  const busyLine = projectVersionsBusyLine(summary);

  async function deleteChosen() {
    setBusy(true);
    try {
      const result = await api.deleteProjectVersions(chosenProject?.projectId ?? null, olderThanDays);
      deletedRef.current = true;
      setStatus(projectVersionsResultLine(result));
      setConfirming(false);
      load();
    } catch (failure) {
      setStatus(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="dashboard-card project-versions-card" data-help="Copies of project files from before each save you made in Code Hangar, kept in its data folder so you can go back. Deleting them never changes your project files.">
      <h3>{PROJECT_VERSIONS_CARD_TITLE}</h3>
      <p className="muted help-copy">{projectVersionsCardLine(summary)}</p>
      {busyLine ? <p className="muted help-copy">{busyLine}</p> : null}
      <ul className="project-versions-list">
        {summary.projects.map((entry) => (
          <li key={entry.projectId} title={entry.path ?? undefined}>
            <strong>{entry.name}</strong>
            <span>{projectVersionsProjectLine(entry)}</span>
          </li>
        ))}
      </ul>
      <div className="project-versions-controls">
        <label>
          <span>Project</span>
          <select value={project} disabled={busy} onChange={(event) => { setProject(event.target.value); setConfirming(false); if (event.target.value === ALL_PROJECTS && age === ALL_AGES) setAge(String(PROJECT_VERSIONS_AGES[1].days)); }} data-help="Choose which project's previous versions to delete, or all of them.">
            <option value={ALL_PROJECTS}>All projects</option>
            {summary.projects.map((entry) => <option key={entry.projectId} value={String(entry.projectId)}>{entry.name}</option>)}
          </select>
        </label>
        <label>
          <span>Saved more than</span>
          <select value={age} disabled={busy} onChange={(event) => { setAge(event.target.value); setConfirming(false); }} data-help="Only versions saved longer ago than this are deleted. Newer ones stay.">
            {PROJECT_VERSIONS_AGES.map((option) => <option key={option.days} value={String(option.days)}>{option.label} ago</option>)}
            {chosenProject ? <option value={ALL_AGES}>Any time (all versions)</option> : null}
          </select>
        </label>
      </div>
      {confirming ? (
        <div className="viewer-versions-confirm" role="group" aria-label="Delete previous versions" aria-describedby={questionId} onKeyDown={onConfirmKeyDown(cancelDelete, busy)}>
          <p id={questionId}>{projectVersionsDeleteQuestion(chosenProject?.name ?? null, olderThanDays, chosenProject?.versions)}</p>
          <button type="button" className="danger-button" disabled={busy} onClick={() => void deleteChosen()} data-help="Delete the chosen previous versions from Code Hangar's data folder. Your project files stay as they are.">{busy ? "Deleting…" : "Delete"}</button>
          <button type="button" autoFocus disabled={busy} onClick={cancelDelete} data-help="Keep the previous versions.">Cancel</button>
        </div>
      ) : (
        <button type="button" ref={triggerRef("delete")} className="danger-button" disabled={busy} onClick={() => { setStatus(null); setConfirming(true); }} data-help="Asks first. Deletes the chosen previous versions from Code Hangar's data folder; your project files stay as they are.">
          <Trash2 size={14} /> Delete versions…
        </button>
      )}
      {status ? <p ref={statusRef} className="muted" role="status" tabIndex={-1}>{status}</p> : null}
    </div>
  );
}
