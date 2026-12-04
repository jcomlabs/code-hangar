import { ChevronDown, ChevronRight, FileText, Folder, Link2, Lock, RefreshCcw } from "lucide-react";
import { memo } from "react";

import { listingKey, type ViewerListing, type ViewerPlace } from "../standalone/standaloneSession";
import { viewerPathKey } from "../standalone/standaloneRouting";
import type { StandaloneFolderEntry } from "../standalone/standaloneTypes";
import { displayLocalPath, formatBytes } from "../ui";

export const VIEWER_FOLDER_REFUSED = "Code Hangar never shows what's inside this folder.";
export const VIEWER_FOLDER_TRUNCATED = "Showing the first 2,000 items in this folder.";
export const VIEWER_FOLDER_EMPTY = "No Markdown or text files here.";

export function viewerHiddenCountLine(count: number): string | null {
  if (count <= 0) return null;
  return count === 1
    ? "1 other file isn't shown because it isn't Markdown or text."
    : `${count.toLocaleString()} other files aren't shown because they aren't Markdown or text.`;
}

/** The plain label on a row that can't be opened. The backend's own reason wins when it gives one. */
export function viewerLockedRowLabel(entry: Pick<StandaloneFolderEntry, "kind" | "openable" | "reason"> & { expandable?: boolean }): string | null {
  if (entry.openable) return null;
  if (entry.reason) return entry.reason;
  // A folder is never "openable" (only files open); one that can be expanded
  // is a plain folder, not a hidden one.
  if (entry.kind === "folder" && entry.expandable) return null;
  if (entry.kind === "link") return "Link: Code Hangar doesn't follow links";
  return "Hidden to protect private data";
}

function Level({
  place,
  relativePath,
  depth,
  listings,
  expanded,
  activeKey,
  onOpen,
  onExpand
}: {
  place: ViewerPlace;
  relativePath: string;
  depth: number;
  listings: Record<string, ViewerListing>;
  expanded: Record<string, true>;
  activeKey: string | null;
  onOpen: (entry: StandaloneFolderEntry) => void;
  onExpand: (relativePath: string) => void;
}) {
  const state = listings[listingKey(place.key, relativePath)];
  if (!state || !state.listing && state.status === "loading") {
    return <p className="viewer-folder-note muted" style={{ paddingLeft: `${depth * 14 + 8}px` }}><RefreshCcw className="spin" size={13} /> Reading this folder…</p>;
  }
  if (state.status === "error") {
    return (
      <p className="viewer-folder-note" role="status" style={{ paddingLeft: `${depth * 14 + 8}px` }}>
        <Lock size={13} /> {state.error}
        {" "}<button className="inline-link" type="button" data-help="Read this folder's list of files again. Nothing is changed." onClick={() => onExpand(relativePath)}>Try again</button>
      </p>
    );
  }
  const listing = state.listing!;
  const hidden = viewerHiddenCountLine(listing.hiddenCount);
  return (
    <>
      {listing.entries.length === 0 ? <p className="viewer-folder-note muted" style={{ paddingLeft: `${depth * 14 + 8}px` }}>{VIEWER_FOLDER_EMPTY}</p> : null}
      <ul className="viewer-folder-level" role={depth === 0 ? "tree" : "group"} aria-label={depth === 0 ? `Files in ${displayLocalPath(place.root)}` : undefined}>
        {listing.entries.map((entry) => {
          const locked = viewerLockedRowLabel(entry);
          const isOpen = Boolean(expanded[listingKey(place.key, entry.relativePath)]);
          const active = activeKey === viewerPathKey(entry.path);
          const folder = entry.kind === "folder";
          const canExpand = folder && entry.expandable && !locked;
          return (
            <li key={entry.relativePath} role="treeitem" aria-expanded={canExpand ? isOpen : undefined} aria-selected={active || undefined}>
              <button
                type="button"
                className={`viewer-folder-row${active ? " active" : ""}${locked ? " locked" : ""}`}
                style={{ paddingLeft: `${depth * 14 + 8}px` }}
                disabled={Boolean(locked) || (folder && !canExpand)}
                onClick={() => canExpand ? onExpand(entry.relativePath) : entry.openable ? onOpen(entry) : undefined}
                data-help={locked
                  ? `${entry.name}: ${locked}.`
                  : folder ? `Show the files in ${entry.name}. Code Hangar reads only its list of names.` : `Read ${entry.name} here. Nothing is added to your projects.`}
              >
                {folder ? (isOpen ? <ChevronDown size={13} /> : <ChevronRight size={13} />) : <span className="viewer-folder-spacer" aria-hidden="true" />}
                {locked ? (entry.kind === "link" ? <Link2 size={14} /> : <Lock size={14} />) : folder ? <Folder size={14} /> : <FileText size={14} />}
                <span className="viewer-folder-name">{entry.name}</span>
                {locked ? <small className="viewer-folder-reason">{locked}</small>
                  : !folder && entry.sizeBytes != null ? <small className="viewer-folder-size">{formatBytes(entry.sizeBytes)}</small> : null}
              </button>
              {canExpand && isOpen ? (
                <Level place={place} relativePath={entry.relativePath} depth={depth + 1} listings={listings} expanded={expanded} activeKey={activeKey} onOpen={onOpen} onExpand={onExpand} />
              ) : null}
            </li>
          );
        })}
      </ul>
      {listing.truncated ? <p className="viewer-folder-note muted" style={{ paddingLeft: `${depth * 14 + 8}px` }}>{VIEWER_FOLDER_TRUNCATED}</p> : null}
      {hidden ? <p className="viewer-folder-note muted" style={{ paddingLeft: `${depth * 14 + 8}px` }}>{hidden}</p> : null}
    </>
  );
}

/** One folder, listed one level at a time on request: names and sizes only, no file is read. */
export const StandaloneFolderList = memo(function StandaloneFolderList({
  place,
  listings,
  expanded,
  activeKey,
  onOpen,
  onExpand
}: {
  place: ViewerPlace;
  listings: Record<string, ViewerListing>;
  expanded: Record<string, true>;
  activeKey: string | null;
  onOpen: (entry: StandaloneFolderEntry) => void;
  onExpand: (relativePath: string) => void;
}) {
  return (
    <nav className="viewer-folder-list" aria-label="Files in this folder">
      <header className="viewer-folder-header">
        <strong title={displayLocalPath(place.root)}>Files in {displayLocalPath(place.root)}</strong>
      </header>
      <Level place={place} relativePath="" depth={0} listings={listings} expanded={expanded} activeKey={activeKey} onOpen={onOpen} onExpand={onExpand} />
    </nav>
  );
});
