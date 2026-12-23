import type { FolderInvestigation } from "../types";
import { formatScanBytes } from "../scanProgress";

type Props = {
  report: FolderInvestigation;
  busy: boolean;
  discoveryBusy: boolean;
  countsOutdated: boolean;
  mutationAvailable: boolean;
  reviewingFolder: boolean;
  onReview: () => void;
  onAdd: () => void;
  onSearch: () => void;
  onReveal: () => void;
  onClose: () => void;
};

function relationText(relation: string) {
  if (relation === "inside-project") return "this folder is inside it";
  if (relation === "contains-project") return "it's inside this folder";
  return relation.replace(/[_-]+/g, " ");
}

export default function FolderInvestigationBanner({
  report, busy, discoveryBusy, countsOutdated, mutationAvailable, reviewingFolder,
  onReview, onAdd, onSearch, onReveal, onClose
}: Props) {
  return (
    <div className="investigation-banner" role="status">
      <div className="investigation-banner-body">
        <strong>Temporary look: {report.path}</strong>
        <span className="muted">
          {report.isOrphan
            ? "This folder isn't part of any project you added."
            : `Linked to ${report.owners.length} project${report.owners.length === 1 ? "" : "s"} you added: ${report.owners.map((owner) => `${owner.name} (${relationText(owner.relation)})`).join(", ")}.`}
          {" "}{countsOutdated
            ? "Files changed here since Code Hangar read this folder; to see what it holds now, close it and look again."
            : <>{report.fileCount.toLocaleString()} file{report.fileCount === 1 ? "" : "s"} · {formatScanBytes(report.totalBytes)}{report.hasGit ? " · Git repository" : ""}{report.explanation && report.explanation.classification !== "file" ? ` · ${report.explanation.classification.replace(/[_-]+/g, " ")}` : ""}.</>}
        </span>
        <span className="muted">
          {reviewingFolder
            ? mutationAvailable
              ? "Review & clean is showing this folder. You can back it up or move it, or delete after a backup that keeps a copy in Recovery. You confirm each action. To delete another way, use Show in File Explorer. Windows' own folders are never changed here."
              : "Review & clean is showing this folder in read-only mode."
            : "This folder hasn't been added to your projects."}
        </span>
      </div>
      {!reviewingFolder && report.rootNodeId != null ? (
        <button type="button" className="secondary-button" onClick={onReview} disabled={busy} data-help="Open Review & clean for this folder. Checking it only reads the files.">Open folder review</button>
      ) : null}
      <button type="button" className="secondary-button" onClick={onAdd} disabled={busy} data-help="Add this folder to your projects and scan it. Scanning only reads your files.">Add to my projects</button>
      <button type="button" className="secondary-button" onClick={onSearch} disabled={busy || discoveryBusy} data-help="Search this folder for projects. Projects you clearly worked on are added for you; you choose the rest.">Search it for projects</button>
      <button type="button" className="secondary-button" onClick={onReveal} data-help="Opens this folder in File Explorer. Opening it changes nothing; anything you delete there is up to you and Windows.">Show in File Explorer</button>
      <button type="button" className="secondary-button" onClick={onClose} disabled={busy} data-help="Code Hangar forgets what it read about this folder. The folder and its files stay where they are.">Close and forget</button>
    </div>
  );
}
