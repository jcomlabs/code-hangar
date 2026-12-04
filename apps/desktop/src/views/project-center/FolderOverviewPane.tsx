import { AlertTriangle, CheckCircle2, FolderOpen } from "lucide-react";

import type { FolderExplanation } from "../../types";
import { formatBytesAtLeast, plainConfidenceLabel } from "../../ui";

export function folderClassificationLabel(value: string): string {
  const readable = value.trim().replace(/[_-]+/g, " ");
  if (!readable) return "Folder";
  return readable.charAt(0).toUpperCase() + readable.slice(1);
}

export function folderInventoryLabel(folder: Pick<FolderExplanation, "fullyScanned" | "scanError">): string {
  if (folder.scanError) return "Couldn’t scan";
  return folder.fullyScanned ? "Fully scanned" : "Not fully scanned";
}

export function FolderOverviewPane({ folder }: { folder: FolderExplanation }) {
  const partialTitle = folder.footprintPartial ? "Not fully scanned. The real size may be larger." : undefined;
  const classification = folderClassificationLabel(folder.classification);
  const inventoryLabel = folderInventoryLabel(folder);

  return (
    <div className="project-home folder-overview">
      <div className="project-home-intro folder-overview-intro">
        <span>Folder</span>
        <div className="folder-overview-title">
          <span className="folder-overview-icon" aria-hidden="true"><FolderOpen size={20} /></span>
          <div>
            <h2>{folder.displayName}</h2>
            <code>{folder.displayPath}</code>
          </div>
        </div>
        <p>{folder.summary}</p>
        <div className="folder-overview-badges" aria-label="What kind of folder this is">
          <span>{classification}</span>
          <span>{plainConfidenceLabel(folder.confidence, "folder match")}</span>
          {folder.protectedLevel ? <span>Protected: contents hidden</span> : null}
        </div>
      </div>

      {folder.scanError ? (
        <div className="project-home-warning folder-overview-warning" role="status">
          <AlertTriangle size={15} />
          <span>{folder.scanError}</span>
        </div>
      ) : !folder.fullyScanned ? (
        <div className="project-home-warning folder-overview-warning" role="status">
          <AlertTriangle size={15} />
          <span>This folder wasn’t fully scanned, so its sizes and item count are at least what’s shown.</span>
        </div>
      ) : null}

      <section className="project-home-section" aria-label="About this folder">
        <div className="project-metric-grid folder-overview-metrics">
          <div>
            <span>Space on disk</span>
            <strong title={partialTitle}>{formatBytesAtLeast(folder.physicalBytes, folder.footprintPartial)}</strong>
          </div>
          <div>
            <span>Total file size</span>
            <strong title={partialTitle}>{formatBytesAtLeast(folder.apparentBytes, folder.footprintPartial)}</strong>
          </div>
          <div>
            <span>Items directly inside</span>
            <strong>{folder.childCount.toLocaleString()}</strong>
          </div>
          <div>
            <span>Scan</span>
            <strong>{inventoryLabel}</strong>
          </div>
        </div>
      </section>

      {folder.signals.length ? (
        <section className="project-home-section folder-overview-evidence">
          <h3>Why Code Hangar thinks so</h3>
          <ul>
            {folder.signals.map((signal) => (
              <li key={signal}><CheckCircle2 size={15} /><span>{signal}</span></li>
            ))}
          </ul>
        </section>
      ) : null}

      {folder.caveats.length ? (
        <section className="project-home-section folder-overview-evidence caveats">
          <h3>Worth knowing</h3>
          <ul>
            {folder.caveats.map((caveat) => (
              <li key={caveat}><AlertTriangle size={15} /><span>{caveat}</span></li>
            ))}
          </ul>
        </section>
      ) : null}
    </div>
  );
}
