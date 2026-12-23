import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { ArrowUp, ClipboardCopy, Copy, File, Folder, FolderOpen, FolderPlus, FolderSearch, HardDrive, Link2, RefreshCcw, Search, ShieldCheck, Square } from "lucide-react";

import { api } from "../api";
import { explorerPathKey } from "../explorerPaths";
import { backendErrorLine, presentBackendError } from "../backendMessage";
import type { ContextMenuItem } from "../ContextMenu";
import type { ExplorerDrive, ExplorerEntry, ExplorerListing, ExplorerMark, ExplorerMeasureProgress } from "../types";
import { announceExplorerMeasureStarted } from "../ExplorerMeasureTasks";
import { EXPLORER_PLACE, lastFolder, rememberFolder, rememberedFoldersLoaded } from "../rememberedFolders";
import { formatBytes } from "../ui";
import "./explorer.css";

export { explorerPathKey };

// Explorer: every folder on this PC's drives with its
// size and a color for projects. A project's root opens the project, like a click in
// Projects; any other folder lists its contents here, in the sidebar.

const ROW_HEIGHT = 30;

export interface ExplorerViewProps {
  /** Folders Find all suggested but that aren't added (lower case, backslashes). */
  looksLikePaths: ReadonlySet<string>;
  /** Bumped when something outside started a measurement (after Find all or Refresh). */
  measureSignal: number;
  /** Changes when a project is added or removed, so the open folder's colors are read again. */
  projectsKey?: string;
  onOpenProject: (projectId: number) => void;
  onAddProject: (path: string) => void;
  onSearchFolder: (path: string) => void;
  onReviewFolder: (path: string) => void;
  onCopyPath: (path: string) => void;
  showRowMenu: (event: MouseEvent<HTMLElement>, label: string, items: ContextMenuItem[]) => void;
  setStatusText: (text: string) => void;
}

export const MARK_LABELS: Record<ExplorerMark, string> = {
  project: "Project",
  containsProject: "Holds a project",
  looksLikeProject: "Looks like a project, not added",
  none: "No project"
};

/** A mark Find all can add: a folder it suggested that isn't added yet. */
export function effectiveMark(entry: Pick<ExplorerEntry, "mark" | "path" | "kind">, looksLikePaths: ReadonlySet<string>): ExplorerMark {
  if (entry.kind !== "folder") return "none";
  if (entry.mark === "none" && looksLikePaths.has(explorerPathKey(entry.path))) return "looksLikeProject";
  return entry.mark;
}

export function entrySizeLabel(entry: Pick<ExplorerEntry, "bytes" | "kind">): string {
  if (entry.kind === "link") return "link";
  return entry.bytes == null ? "…" : formatBytes(entry.bytes);
}

/** "3 min ago", "yesterday", or the date. */
export function measuredAgo(iso: string | null, now = Date.now()): string {
  if (!iso) return "never";
  const at = Date.parse(iso);
  if (!Number.isFinite(at)) return "earlier";
  const minutes = Math.max(0, Math.round((now - at) / 60_000));
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.round(hours / 24);
  return days === 1 ? "yesterday" : `${days} days ago`;
}

export function measuringLine(progress: ExplorerMeasureProgress): string {
  const files = progress.files >= 1_000_000 ? `${(progress.files / 1_000_000).toFixed(1)} M` : progress.files.toLocaleString("en-US");
  return `Measuring… ${files} files, ${formatBytes(progress.bytes)} so far`;
}

export function driveStatusLine(drive: ExplorerDrive, progress: ExplorerMeasureProgress | null): string {
  if (progress?.state === "running") return measuringLine(progress);
  if (progress?.state === "failed") return progress.message ?? "The last measurement didn't finish.";
  if (drive.measuredAt) {
    return `Measured ${measuredAgo(drive.measuredAt)}${drive.measureComplete ? "" : " (stopped early)"}`;
  }
  return "Not measured yet. You can browse it now; press Measure this drive to see sizes.";
}

/** `C:\Users\user\Docs` → [["C:", "C:\"], ["Users", "C:\Users"], ["user", "C:\Users\user"], ["Docs", "C:\Users\user\Docs"]] */
export function breadcrumbs(path: string): Array<[string, string]> {
  const parts = path.replace(/\\+$/, "").split("\\").filter(Boolean);
  const out: Array<[string, string]> = [];
  let current = "";
  for (const [index, part] of parts.entries()) {
    current = index === 0 ? `${part}\\` : `${current.replace(/\\$/, "")}\\${part}`;
    out.push([part, current]);
  }
  return out;
}

function VirtualRows<T>({ items, renderRow, rowKey, label }: { items: T[]; renderRow: (item: T) => ReactNode; rowKey: (item: T) => string; label: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(480);
  useEffect(() => {
    const node = ref.current;
    if (!node || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => setHeight(node.clientHeight || 480));
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    // A new folder starts at its top.
    if (ref.current) ref.current.scrollTop = 0;
    setScrollTop(0);
  }, [items]);
  const start = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - 8);
  const end = Math.min(items.length, Math.ceil((scrollTop + height) / ROW_HEIGHT) + 8);
  return (
    <div ref={ref} className="explorer-rows" role="list" aria-label={label} onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}>
      <div style={{ height: items.length * ROW_HEIGHT, position: "relative" }}>
        {items.slice(start, end).map((item, offset) => (
          <div key={rowKey(item)} role="listitem" className="explorer-row-slot" style={{ top: (start + offset) * ROW_HEIGHT, height: ROW_HEIGHT }}>
            {renderRow(item)}
          </div>
        ))}
      </div>
    </div>
  );
}

export function ExplorerView(props: ExplorerViewProps) {
  const { looksLikePaths, measureSignal, projectsKey, onOpenProject, onAddProject, onSearchFolder, onReviewFolder, onCopyPath, showRowMenu, setStatusText } = props;
  const [drives, setDrives] = useState<ExplorerDrive[] | null>(null);
  const [path, setPath] = useState<string | null>(() => lastFolder(EXPLORER_PLACE) ?? null);
  const [listing, setListing] = useState<ExplorerListing | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [jobs, setJobs] = useState<Record<string, ExplorerMeasureProgress>>({});
  const listTicket = useRef(0);
  const pathRef = useRef(path);
  const rememberedRef = useRef(path);
  const jobsRef = useRef(jobs);
  useEffect(() => {
    pathRef.current = path;
  }, [path]);
  useEffect(() => {
    jobsRef.current = jobs;
  }, [jobs]);
  useEffect(() => {
    // The folder left open last time is in the encrypted list, which can open after this view.
    let shown = true;
    void rememberedFoldersLoaded().then(() => {
      if (!shown || pathRef.current !== null || rememberedRef.current !== null) return;
      const last = lastFolder(EXPLORER_PLACE) ?? null;
      rememberedRef.current = last;
      setPath(last);
    });
    return () => { shown = false; };
  }, []);

  const loadDrives = useCallback(async () => {
    try {
      const loaded = await api.explorerDrives();
      setDrives(loaded);
      setJobs((current) => {
        const next = { ...current };
        for (const drive of loaded) if (drive.measuring) next[drive.letter] = drive.measuring;
        return next;
      });
    } catch (loadError) {
      setError(presentBackendError(loadError).reason);
    }
  }, []);

  const loadListing = useCallback(async (target: string) => {
    const ticket = ++listTicket.current;
    setLoading(true);
    setError(null);
    try {
      const loaded = await api.explorerList(target);
      if (ticket === listTicket.current) setListing(loaded);
    } catch (loadError) {
      if (ticket === listTicket.current) {
        setListing(null);
        setError(presentBackendError(loadError).reason);
      }
    } finally {
      if (ticket === listTicket.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadDrives();
  }, [loadDrives, measureSignal]);

  // A folder added as a project (or removed) changes its color in the open listing.
  const seenProjectsKey = useRef(projectsKey);
  useEffect(() => {
    if (seenProjectsKey.current === projectsKey) return;
    seenProjectsKey.current = projectsKey;
    const open = pathRef.current;
    if (open) void loadListing(open);
  }, [loadListing, projectsKey]);

  useEffect(() => {
    if (rememberedRef.current !== path) {
      rememberedRef.current = path;
      rememberFolder(EXPLORER_PLACE, path);
    }
    if (path) void loadListing(path);
    else {
      listTicket.current += 1;
      setListing(null);
      setLoading(false);
      setError(null);
    }
  }, [loadListing, path]);

  const running = useMemo(() => Object.values(jobs).some((job) => job.state === "running"), [jobs]);
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => {
      void api.explorerMeasureStatus().then((statuses) => {
        const before = jobsRef.current;
        const finished = statuses.filter((status) => before[status.drive]?.state === "running" && status.state !== "running");
        const next = { ...before };
        for (const status of statuses) next[status.drive] = status;
        jobsRef.current = next;
        setJobs(next);
        if (finished.length > 0) {
          const last = finished[finished.length - 1];
          setStatusText(last.state === "completed"
            ? `Measured ${last.path} (${last.files.toLocaleString()} files).`
            : last.state === "stopped"
              ? `Measuring ${last.path} stopped. The sizes measured so far are kept.`
              : `Measuring ${last.path} didn't finish${last.message ? `: ${last.message}` : "."}`);
          void loadDrives();
          const open = pathRef.current;
          if (open && finished.some((status) => open.toUpperCase().startsWith(status.drive))) void loadListing(open);
        }
      }).catch(() => undefined);
    }, 1000);
    return () => window.clearInterval(timer);
  }, [loadDrives, loadListing, running, setStatusText]);

  const measureDrive = useCallback(async (drive: ExplorerDrive) => {
    try {
      const progress = await api.explorerMeasureDrive(drive.letter);
      setJobs((current) => ({ ...current, [drive.letter]: progress }));
      announceExplorerMeasureStarted();
      setStatusText(`Measuring ${drive.letter} in the background. You can keep working; nothing is opened or changed.`);
    } catch (measureError) {
      setStatusText(backendErrorLine(measureError, `measure ${drive.letter}`));
    }
  }, [setStatusText]);

  const stopMeasuring = useCallback(async (drive: string) => {
    try {
      await api.explorerMeasureStop(drive);
      setStatusText(`Stopping the measurement of ${drive}. What it measured so far is kept.`);
    } catch (stopError) {
      setStatusText(backendErrorLine(stopError, `stop measuring ${drive}`));
    }
  }, [setStatusText]);

  const rescanFolder = useCallback(async (folder: string) => {
    try {
      const progress = await api.explorerMeasureFolder(folder);
      setJobs((current) => ({ ...current, [progress.drive]: progress }));
      announceExplorerMeasureStarted();
      setStatusText(`Measuring ${folder} again in the background.`);
    } catch (rescanError) {
      setStatusText(backendErrorLine(rescanError, `measure ${folder} again`));
    }
  }, [setStatusText]);

  const reveal = useCallback(async (target: string) => {
    try {
      await api.explorerReveal(target);
    } catch (revealError) {
      setStatusText(backendErrorLine(revealError, "show it in File Explorer"));
    }
  }, [setStatusText]);

  const openEntry = useCallback((entry: ExplorerEntry) => {
    if (entry.kind === "link") {
      setStatusText(`${entry.name} is a link to another folder. Explorer doesn't follow links, so nothing is counted twice.`);
      return;
    }
    if (entry.kind === "file") return;
    if (entry.mark === "project" && entry.projectId != null) {
      onOpenProject(entry.projectId);
      return;
    }
    setPath(entry.path);
  }, [onOpenProject, setStatusText]);

  const entryMenu = useCallback((entry: ExplorerEntry, event: MouseEvent<HTMLElement>) => {
    const mark = effectiveMark(entry, looksLikePaths);
    const isFolder = entry.kind === "folder";
    const items: ContextMenuItem[] = [];
    if (mark === "project" && entry.projectId != null) {
      const projectId = entry.projectId;
      items.push(
        { id: "open-project", label: "Open project", section: "Open", help: `Open ${entry.name} the same way as from Projects.`, icon: <FolderOpen size={15} />, onSelect: () => onOpenProject(projectId) },
        { id: "list-here", label: "List its folders here", help: "See what takes space inside this project, folder by folder, without opening it.", icon: <Folder size={15} />, onSelect: () => setPath(entry.path) }
      );
    } else if (isFolder) {
      items.push({ id: "open-folder", label: "Open folder here", section: "Open", help: "List this folder's contents here, biggest first.", icon: <Folder size={15} />, onSelect: () => setPath(entry.path) });
    }
    items.push({ id: "reveal", label: "Show in File Explorer", section: isFolder || mark === "project" ? undefined : "Open", help: "Open it in Windows File Explorer. Code Hangar doesn't open or run the files.", icon: <FolderSearch size={15} />, onSelect: () => void reveal(entry.path) });
    items.push({ id: "copy-path", label: "Copy path", help: "Copy the full path to the clipboard.", icon: <Copy size={15} />, onSelect: () => onCopyPath(entry.path) });
    if (isFolder && mark !== "project") {
      items.push(
        { id: "add-project", label: "Add as project", section: "Projects", help: "Add this folder to Code Hangar as a project and scan it. Scanning only reads your files.", icon: <FolderPlus size={15} />, onSelect: () => onAddProject(entry.path) },
        { id: "search-projects", label: "Search this folder for projects", help: "Look inside this folder for projects your AI apps worked on.", icon: <Search size={15} />, onSelect: () => onSearchFolder(entry.path) }
      );
    }
    if (isFolder) {
      items.push(
        { id: "review", label: "Review & clean", section: "Clean up", help: "Check what could be cleaned in this folder. It isn't added to your projects, so Code Hangar deletes here only after a backup that keeps a copy in Recovery, and never changes Windows' own folders. To delete another way, use Show in File Explorer.", icon: <ShieldCheck size={15} />, onSelect: () => onReviewFolder(entry.path) },
        { id: "rescan", label: "Rescan sizes", help: "Measure this folder again. Only names, sizes and dates are read.", icon: <RefreshCcw size={15} />, onSelect: () => void rescanFolder(entry.path) }
      );
    }
    showRowMenu(event, entry.name, items);
  }, [looksLikePaths, onAddProject, onCopyPath, onOpenProject, onReviewFolder, onSearchFolder, rescanFolder, reveal, showRowMenu]);

  const driveMenu = useCallback((drive: ExplorerDrive, event: MouseEvent<HTMLElement>) => {
    const isRunning = jobs[drive.letter]?.state === "running";
    showRowMenu(event, `${drive.letter} ${drive.label}`.trim(), [
      { id: "open-drive", label: "Open drive here", section: "Open", help: "List this drive's folders here, biggest first.", icon: <HardDrive size={15} />, onSelect: () => setPath(drive.path) },
      { id: "reveal", label: "Show in File Explorer", icon: <FolderSearch size={15} />, help: "Open this drive in Windows File Explorer.", onSelect: () => void reveal(drive.path) },
      { id: "copy-path", label: "Copy path", icon: <ClipboardCopy size={15} />, help: "Copy the drive's path to the clipboard.", onSelect: () => onCopyPath(drive.path) },
      isRunning
        ? { id: "stop", label: "Stop measuring", section: "Sizes", icon: <Square size={15} />, help: "Stop. What was measured so far is kept.", onSelect: () => void stopMeasuring(drive.letter) }
        : { id: "measure", label: "Measure this drive", section: "Sizes", icon: <RefreshCcw size={15} />, help: "Measure every folder on this drive in the background. Only names, sizes and dates are read.", onSelect: () => void measureDrive(drive) },
      { id: "search-projects", label: "Search this drive for projects", section: "Projects", icon: <Search size={15} />, help: "Look on this drive for projects your AI apps worked on.", onSelect: () => onSearchFolder(drive.path) }
    ]);
  }, [jobs, measureDrive, onCopyPath, onSearchFolder, reveal, showRowMenu, stopMeasuring]);

  const currentDrive = path ? drives?.find((drive) => path.toUpperCase().startsWith(drive.letter)) ?? null : null;
  const currentJob = currentDrive ? jobs[currentDrive.letter] ?? null : null;
  const total = listing?.totalBytes ?? listing?.entries.reduce((sum, entry) => sum + (entry.bytes ?? 0), 0) ?? 0;

  const renderEntry = (entry: ExplorerEntry) => {
    const mark = effectiveMark(entry, looksLikePaths);
    const share = total > 0 && entry.bytes != null ? Math.min(100, (entry.bytes / total) * 100) : 0;
    const icon = entry.kind === "file" ? <File size={14} /> : entry.kind === "link" ? <Link2 size={14} /> : <Folder size={14} />;
    const help = entry.kind === "file"
      ? `${entry.name}: ${entrySizeLabel(entry)}. Right-click to show it in File Explorer.`
      : entry.kind === "link"
        ? `${entry.name} is a link to another folder. It isn't followed or counted.`
        : mark === "project"
          ? `${entry.name} is a project: ${entrySizeLabel(entry)}. Click to open it. Right-click for more.`
          : `${entry.name}: ${entrySizeLabel(entry)}${entry.files != null ? `, ${entry.files.toLocaleString("en-US")} files` : ""}. ${MARK_LABELS[mark]}. Click to list it. Right-click for more.`;
    return (
      <button
        type="button"
        className={`explorer-row kind-${entry.kind} mark-${mark}`}
        onClick={() => openEntry(entry)}
        onContextMenu={(event) => entryMenu(entry, event)}
        data-help={help}
        aria-label={`${entry.name}, ${entrySizeLabel(entry)}, ${entry.kind === "folder" ? MARK_LABELS[mark] : entry.kind}`}
      >
        <span className="explorer-row-bar" style={{ width: `${share}%` }} aria-hidden="true" />
        <span className="explorer-row-icon" aria-hidden="true">{icon}</span>
        <span className="explorer-row-name">{entry.name}</span>
        <span className={`explorer-row-size ${entry.bytes == null ? "unknown" : ""}`} title={entry.bytes == null && entry.kind !== "link" ? "Not measured yet" : undefined}>{entrySizeLabel(entry)}</span>
      </button>
    );
  };

  return (
    <section className="pane-section explorer-view" aria-label="Explorer">
      <div className="explorer-toolbar">
        <nav className="explorer-breadcrumbs" aria-label="Folder path">
          <button type="button" onClick={() => setPath(null)} data-help="Show this PC's drives." className={path ? "" : "current"}>This PC</button>
          {path ? breadcrumbs(path).map(([name, target], index, all) => (
            <span key={target}>
              <span aria-hidden="true">›</span>
              <button type="button" className={index === all.length - 1 ? "current" : ""} onClick={() => setPath(target)} data-help={`Go to ${target}`}>{name}</button>
            </span>
          )) : null}
        </nav>
        {path ? (
          <div className="explorer-toolbar-actions">
            <button type="button" className="icon-button" aria-label="Up one folder" data-help="Go up one folder." onClick={() => setPath(listing?.parent ?? null)}>
              <ArrowUp size={14} />
            </button>
            <button type="button" className="icon-button" aria-label="Rescan sizes of this folder" data-help="Measure this folder again in the background. Only names, sizes and dates are read." disabled={currentJob?.state === "running"} onClick={() => void rescanFolder(path)}>
              <RefreshCcw size={14} className={currentJob?.state === "running" ? "spin" : undefined} />
            </button>
          </div>
        ) : null}
      </div>

      <ul className="explorer-legend" aria-label="What the colors mean">
        {(["project", "containsProject", "looksLikeProject", "none"] as ExplorerMark[]).map((mark) => (
          <li key={mark} className={`mark-${mark}`}><span aria-hidden="true" />{MARK_LABELS[mark]}</li>
        ))}
      </ul>

      {currentJob?.state === "running" ? (
        <div className="explorer-measuring" role="status">
          <span>{measuringLine(currentJob)}</span>
          <button type="button" className="secondary-button compact" onClick={() => void stopMeasuring(currentJob.drive)} data-help="Stop. What was measured so far is kept.">Stop</button>
        </div>
      ) : null}

      {error ? <p className="explorer-note error" role="alert">{error}</p> : null}

      {!path ? (
        <div className="explorer-drives" role="list" aria-label="Drives">
          {drives === null ? <p className="explorer-note">Reading this PC's drives…</p> : null}
          {drives?.length === 0 ? <p className="explorer-note">No local drives found.</p> : null}
          {drives?.map((drive) => {
            const progress = jobs[drive.letter] ?? null;
            const used = drive.totalBytes != null && drive.freeBytes != null ? drive.totalBytes - drive.freeBytes : null;
            const usedShare = used != null && drive.totalBytes ? Math.min(100, (used / drive.totalBytes) * 100) : 0;
            const isRunning = progress?.state === "running";
            return (
              <div key={drive.letter} className="explorer-drive" role="listitem">
                <button type="button" className="explorer-drive-open" onClick={() => setPath(drive.path)} onContextMenu={(event) => driveMenu(drive, event)} data-help={`List ${drive.letter}'s folders, biggest first. Right-click for more.`}>
                  <span className="explorer-drive-title">
                    <HardDrive size={15} aria-hidden="true" />
                    <strong>{drive.letter}</strong>
                    <span>{drive.label || (drive.connection === "internal" ? "Local disk" : "External disk")}</span>
                    {drive.connection !== "internal" ? <small className="explorer-drive-tag">{drive.connection === "removable" ? "Removable" : "USB"}</small> : null}
                  </span>
                  <span className="explorer-drive-space">
                    {used != null && drive.totalBytes != null ? `${formatBytes(used)} used of ${formatBytes(drive.totalBytes)}` : "Size not known"}
                  </span>
                  <span className="explorer-drive-bar" aria-hidden="true"><span style={{ width: `${usedShare}%` }} /></span>
                  <small className="explorer-drive-status">{driveStatusLine(drive, progress)}</small>
                </button>
                {isRunning ? (
                  <button type="button" className="secondary-button compact" onClick={() => void stopMeasuring(drive.letter)} data-help="Stop. What was measured so far is kept.">Stop</button>
                ) : (
                  <button type="button" className="secondary-button compact" onClick={() => void measureDrive(drive)} data-help="Measure every folder on this drive in the background. Only names, sizes and dates are read; you can keep working.">
                    {drive.measuredAt ? "Measure again" : "Measure this drive"}
                  </button>
                )}
              </div>
            );
          })}
        </div>
      ) : (
        <>
          {loading && !listing ? <p className="explorer-note">Reading {path}…</p> : null}
          {listing ? (
            <>
              <p className="explorer-summary">
                {listing.totalBytes != null ? formatBytes(listing.totalBytes) : "Size not known yet"}
                {" · "}
                {listing.entries.length + listing.moreCount} item{listing.entries.length + listing.moreCount === 1 ? "" : "s"}
                {loading ? " · updating…" : ""}
              </p>
              {listing.entries.length === 0 ? <p className="explorer-note">This folder is empty.</p> : (
                <VirtualRows items={listing.entries} rowKey={(entry) => entry.path} renderRow={renderEntry} label={`Contents of ${listing.path}`} />
              )}
              {listing.moreCount > 0 ? (
                <p className="explorer-note">And {listing.moreCount.toLocaleString("en-US")} more items ({formatBytes(listing.moreBytes)} measured) not listed.</p>
              ) : null}
              {listing.unknownCount > 0 ? (
                <p className="explorer-note">
                  {listing.unknownCount} folder{listing.unknownCount === 1 ? "" : "s"} not measured yet.{" "}
                  {currentJob?.state !== "running" ? (
                    <button type="button" className="link-button" onClick={() => void rescanFolder(listing.path)} data-help="Measures this folder and each folder in it, in the background. Only names, sizes and dates are read.">Measure sizes here</button>
                  ) : null}
                  {!listing.driveMeasured && currentDrive && currentJob?.state !== "running" ? (
                    <>
                      {" · "}
                      <button type="button" className="link-button" onClick={() => void measureDrive(currentDrive)} data-help="Measures the whole drive in the background and keeps the sizes of its biggest folders. It can take a while; you can keep working.">Measure {currentDrive.letter}</button>
                    </>
                  ) : null}
                </p>
              ) : null}
            </>
          ) : null}
        </>
      )}
    </section>
  );
}
