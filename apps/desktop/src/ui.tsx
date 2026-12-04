import { ChevronDown, ChevronUp, CircleHelp } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { activeApplicationDialog } from "./useDialogFocusTrap";
import type { DanglingAfter, FilePreview, OrphanStatus } from "./types";

// Shared presentational helpers used by App and the extracted view modules.
// Keeping these here (rather than in App.tsx) lets views import them without a
// circular dependency on App.

export function SectionTitle({ icon, label, trailing }: { icon: ReactNode; label: string; trailing?: ReactNode }) {
  return (
    <div className="section-title">
      {icon}
      <span>{label}</span>
      {trailing ? <span className="section-title-trailing">{trailing}</span> : null}
    </div>
  );
}

export interface HelpPopoverAnchor {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

export interface HelpPopoverPlacement {
  left: number;
  top: number;
  maxHeight: number;
  side: "above" | "below";
}

export function placeHelpPopover(
  anchor: HelpPopoverAnchor,
  panelWidth: number,
  panelHeight: number,
  viewportWidth: number,
  viewportHeight: number,
  margin = 12,
  gap = 8
): HelpPopoverPlacement {
  const usableWidth = Math.max(1, viewportWidth - margin * 2);
  const measuredWidth = Math.min(Math.max(1, panelWidth), usableWidth);
  const belowSpace = Math.max(1, viewportHeight - margin - anchor.bottom - gap);
  const aboveSpace = Math.max(1, anchor.top - margin - gap);
  const side = panelHeight <= belowSpace || belowSpace >= aboveSpace ? "below" : "above";
  const maxHeight = side === "below" ? belowSpace : aboveSpace;
  const visibleHeight = Math.min(Math.max(1, panelHeight), maxHeight);
  const maxLeft = Math.max(margin, viewportWidth - measuredWidth - margin);
  const left = Math.min(Math.max(anchor.right - measuredWidth, margin), maxLeft);
  const desiredTop = side === "below"
    ? anchor.bottom + gap
    : anchor.top - gap - visibleHeight;
  const maxTop = Math.max(margin, viewportHeight - visibleHeight - margin);
  return {
    left,
    top: Math.min(Math.max(desiredTop, margin), maxTop),
    maxHeight,
    side
  };
}

/**
 * The "?" button's hint. A title that already ends a sentence, such as
 * "Which option should I pick?", gets no extra full stop ("…pick?." read oddly).
 */
export function helpTriggerHint(label: string, title: string) {
  const trimmed = title.trim();
  return `${label} Opens a simple explanation of ${trimmed}${/[.?!…]$/.test(trimmed) ? "" : "."}`;
}

/** The band of the screen where a "?" button can really be seen: below any sticky header that covers its scroll area, and inside that area. */
export interface HelpVisibleBand {
  top: number;
  bottom: number;
}

/**
 * True once the "?" button has scrolled out of sight, so its open panel should close.
 * `band` is where the button can really be seen; without one it is the whole window.
 * A button counts as gone once its middle passes an edge of that band, so a "?"
 * that slides under a sticky header (for example .tool-workspace-header) closes its panel.
 */
export function helpAnchorOutOfView(anchor: HelpPopoverAnchor, viewportWidth: number, viewportHeight: number, band?: HelpVisibleBand) {
  if (anchor.right - anchor.left <= 0 && anchor.bottom - anchor.top <= 0) return true;
  const top = Math.max(0, band?.top ?? 0);
  const bottom = Math.min(viewportHeight, band?.bottom ?? viewportHeight);
  const middle = (anchor.top + anchor.bottom) / 2;
  return middle <= top || middle >= bottom || anchor.right <= 0 || anchor.left >= viewportWidth;
}

/**
 * Where `trigger` can be seen: inside every scroll area around it, and below each
 * sticky header that sits at the top of one of those areas (one the trigger isn't
 * part of). Reads the page's layout, so it runs only in the browser.
 */
export function helpTriggerVisibleBand(trigger: HTMLElement, viewportHeight: number): HelpVisibleBand {
  let top = 0;
  let bottom = viewportHeight;
  const view = trigger.ownerDocument.defaultView;
  if (!view) return { top, bottom };
  const triggerTop = trigger.getBoundingClientRect().top;
  for (let area = trigger.parentElement; area; area = area.parentElement) {
    const style = view.getComputedStyle(area);
    if (!/(auto|scroll|hidden|clip)/.test(style.overflowY)) continue;
    const rect = area.getBoundingClientRect();
    top = Math.max(top, rect.top);
    bottom = Math.min(bottom, rect.bottom);
    for (const child of Array.from(area.children)) {
      if (!(child instanceof HTMLElement) || child.contains(trigger)) continue;
      const childStyle = view.getComputedStyle(child);
      if (childStyle.position !== "sticky" || childStyle.top === "auto") continue;
      const header = child.getBoundingClientRect();
      // A header further down the page, not yet stuck, covers nothing above it.
      if (header.height <= 0 || header.top > triggerTop) continue;
      top = Math.max(top, header.bottom);
    }
  }
  return { top, bottom };
}

export function HelpPopover({
  title,
  label = "What is this?",
  compact = false,
  children
}: {
  title: string;
  label?: string;
  compact?: boolean;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const [placement, setPlacement] = useState<HelpPopoverPlacement | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const panelId = useId();
  const portalTarget = typeof document === "undefined"
    ? null
    : document.querySelector<HTMLElement>(".app-shell") ?? document.body;

  useLayoutEffect(() => {
    if (!open) {
      setPlacement(null);
      return;
    }
    const updatePlacement = () => {
      const trigger = triggerRef.current;
      const panel = panelRef.current;
      if (!trigger || !panel) return;
      const anchor = trigger.getBoundingClientRect();
      if (helpAnchorOutOfView(anchor, window.innerWidth, window.innerHeight, helpTriggerVisibleBand(trigger, window.innerHeight))) {
        setOpen(false);
        return;
      }
      const bounds = panel.getBoundingClientRect();
      setPlacement(placeHelpPopover(
        anchor,
        bounds.width,
        bounds.height,
        window.innerWidth,
        window.innerHeight
      ));
    };
    updatePlacement();
    window.addEventListener("resize", updatePlacement);
    window.addEventListener("scroll", updatePlacement, true);
    window.visualViewport?.addEventListener("resize", updatePlacement);
    return () => {
      window.removeEventListener("resize", updatePlacement);
      window.removeEventListener("scroll", updatePlacement, true);
      window.visualViewport?.removeEventListener("resize", updatePlacement);
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const dismissOnPointer = (event: PointerEvent) => {
      const target = event.target as Node;
      if (triggerRef.current?.contains(target) || panelRef.current?.contains(target)) return;
      setOpen(false);
    };
    const dismissOnKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      // A newer modal may cover the opener. Dismiss the old note without
      // taking that modal's Escape or restoring focus behind it.
      const modal = activeApplicationDialog();
      setOpen(false);
      if (modal && !modal.contains(triggerRef.current)) return;
      event.preventDefault();
      event.stopPropagation();
      triggerRef.current?.focus({ preventScroll: true });
    };
    // Tab leaves the help button for the next control on the page, never for the
    // note (the note is added at the end of the window). Left open, the note
    // covers the very controls focus has just reached.
    const dismissOnFocusElsewhere = (event: FocusEvent) => {
      const target = event.target as Node;
      if (triggerRef.current?.contains(target) || panelRef.current?.contains(target)) return;
      setOpen(false);
    };
    window.addEventListener("pointerdown", dismissOnPointer);
    window.addEventListener("keydown", dismissOnKey, true);
    window.addEventListener("focusin", dismissOnFocusElsewhere);
    return () => {
      window.removeEventListener("pointerdown", dismissOnPointer);
      window.removeEventListener("keydown", dismissOnKey, true);
      window.removeEventListener("focusin", dismissOnFocusElsewhere);
    };
  }, [open]);

  const panel = open && portalTarget ? createPortal(
    <div
      id={panelId}
      ref={panelRef}
      className="help-popover-panel"
      role="note"
      data-side={placement?.side ?? "below"}
      style={placement
        ? { left: placement.left, top: placement.top, maxHeight: placement.maxHeight }
        : { left: 0, top: 0, visibility: "hidden" }}
    >
      <header className="help-popover-head">
        <strong>{title}</strong>
        <button
          type="button"
          className="help-popover-close"
          aria-label="Close"
          data-help={`Close the explanation of ${title}.`}
          onClick={() => {
            setOpen(false);
            triggerRef.current?.focus({ preventScroll: true });
          }}
        >
          ×
        </button>
      </header>
      <div>{children}</div>
    </div>,
    portalTarget
  ) : null;

  return (
    <span className={`help-popover${compact ? " compact" : ""}`}>
      <button
        ref={triggerRef}
        className="help-popover-trigger"
        type="button"
        aria-label={compact ? `${label} ${title}` : undefined}
        title={compact ? label : undefined}
        aria-expanded={open}
        aria-controls={panelId}
        data-help={helpTriggerHint(label, title)}
        onClick={() => setOpen((value) => !value)}
      >
        <CircleHelp size={15} />
        {compact ? null : <span>{label}</span>}
      </button>
      {panel}
    </span>
  );
}

export function ExpandableText({
  text,
  className = "",
  threshold = 180,
  expandLabel = "Show full text"
}: {
  text: string;
  className?: string;
  threshold?: number;
  expandLabel?: string;
}) {
  const [expanded, setExpanded] = useState(false);
  const canCollapse = text.length > threshold || text.split(/\r?\n/).length > 3;
  return (
    <div className={`expandable-text${expanded ? " expanded" : ""}${className ? ` ${className}` : ""}`}>
      <div>{text}</div>
      {canCollapse ? (
        <button type="button" onClick={() => setExpanded((value) => !value)} aria-expanded={expanded}>
          {expanded ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
          {expanded ? "Show less" : expandLabel}
        </button>
      ) : null}
    </div>
  );
}

/** Sizes the way Windows Explorer shows them: 1 KB = 1,024 bytes. */
export function formatBytes(value: number) {
  if (!Number.isFinite(value)) return "Not known yet";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let scaled = Math.max(0, value);
  let unitIndex = 0;
  while (scaled >= 1024 && unitIndex < units.length - 1) {
    scaled /= 1024;
    unitIndex += 1;
  }
  return unitIndex === 0 ? `${Math.round(scaled)} B` : `${scaled.toFixed(1)} ${units[unitIndex]}`;
}

export function formatOptionalBytes(value?: number | null) {
  return value == null ? "Not known yet" : formatBytes(value);
}

/**
 * A size that may be a floor: "+" when the scan stopped early, added only to a
 * known size, so an unknown one never reads "Not known yet+".
 */
export function formatBytesAtLeast(value: number | null | undefined, partial: boolean) {
  const label = formatOptionalBytes(value);
  return partial && value != null && Number.isFinite(value) ? `${label}+` : label;
}

/**
 * The one confidence scale (the interface wording contract, "How sure a finding is"),
 * highest first. It follows docs/ui_principles.md: High states a fact, Medium
 * is "very likely", Low is "maybe", and anything unknown is "can't tell". It
 * says how certain Code Hangar is, never whether something is safe to delete.
 */
export const CONFIDENCE_SCALE = ["Sure", "Very likely", "Maybe", "Can't tell"] as const;
export type ConfidenceWord = (typeof CONFIDENCE_SCALE)[number];

/**
 * What a confidence value describes, which decides how high the scale may go.
 * - "finding": something Code Hangar matched: project suggestions, links
 *   between files, conversation-to-project links, kinds of folder, and
 *   Forgotten projects. The backend rates a forgotten project High when it has
 *   3 or more reasons (hangar-db lost_project_confidence), but it also counts
 *   "matches your word" and "not fully scanned", so DiscoverView's
 *   lostCandidateConfidence counts only the reasons that suggest the project
 *   was left alone: 3+ read "Sure", 2 "Very likely", 1 "Maybe".
 * - "hint": files with no known links, possible duplicates (until Compare every
 *   byte has run) and possible link problems. A hint is not proof, so it is
 *   never "Sure": High stops at "Very likely".
 */
export type ConfidenceSubject = "finding" | "hint";

/**
 * The scale word for a backend confidence value. Every screen gets its
 * confidence word from here, so no two places can rate the same thing
 * differently. A value outside the scale is never shown raw: it reads
 * "Can't tell".
 */
export function confidenceWord(value?: string | null, subject: ConfidenceSubject = "finding"): ConfidenceWord {
  switch (value?.trim().toLowerCase() ?? "") {
    case "exact":
    case "certain":
    case "confirmed":
    case "sure":
    case "high":
    case "strong":
      return subject === "hint" ? "Very likely" : "Sure";
    case "very likely":
    case "medium":
    case "moderate":
    case "possible":
      return "Very likely";
    case "maybe":
    case "low":
    case "weak":
      return "Maybe";
    default:
      return "Can't tell";
  }
}

// Subjects that name a hint rather than a finding (see ConfidenceSubject):
// files with no known links, possible link problems and duplicate matches.
const HINT_CONFIDENCE_SUBJECTS = new Set(["signal", "local signal", "candidate match"]);

/**
 * "{What}: {scale word}", for example "Link: Sure", "Folder match: Maybe" or,
 * for a hint, "How sure: Very likely". The word comes from confidenceWord.
 */
export function plainConfidenceLabel(value?: string | null, subject = "match") {
  const trimmedSubject = subject.trim();
  const normalizedSubject = trimmedSubject.toLowerCase();
  const label = normalizedSubject === "local signal" || normalizedSubject === "signal"
    ? "How sure"
    : normalizedSubject === "candidate match" || normalizedSubject === "match"
      ? "Match"
      : `${trimmedSubject.charAt(0).toUpperCase()}${trimmedSubject.slice(1)}`;
  return `${label}: ${confidenceWord(value, HINT_CONFIDENCE_SUBJECTS.has(normalizedSubject) ? "hint" : "finding")}`;
}

export function storedBooleanPreference(value: string | null, fallback: boolean) {
  if (value === "true") return true;
  if (value === "false") return false;
  return fallback;
}

type PreviewFileIdentity = Pick<FilePreview, "displayName" | "displayPath" | "path" | "fileKind">;

export function previewFileTypeLabel(preview?: PreviewFileIdentity | null) {
  if (!preview) return "None";
  if (preview.fileKind === "directory") return "Folder";
  if (preview.fileKind === "cloudPlaceholder") return "Online-only file (not downloaded)";
  if (preview.fileKind === "symlink") return "Link";
  if (preview.fileKind === "binary") return "Non-text file";
  if (preview.fileKind === "unsupported") return "File type not supported";

  const name = preview.displayName.toLowerCase();
  const extension = fileExtension(name);
  if (name === "package.json") return "Package settings (JSON)";
  if (["tsconfig.json", "jsconfig.json", "composer.json"].includes(name)) return "Settings file (JSON)";
  if (extension === "json" || extension === "jsonc") return "JSON";
  if (extension === "yaml" || extension === "yml") return "YAML";
  if (extension === "toml") return "TOML";
  if (extension === "md" || extension === "mdx" || extension === "markdown") return "Markdown";
  if (["js", "jsx", "ts", "tsx", "rs", "py", "sh", "ps1", "css", "html"].includes(extension)) return "Code";
  if (preview.fileKind === "markdown") return "Document";
  if (preview.fileKind === "text") return "Text";
  return preview.fileKind;
}

export function quickOpenLocationLabel(path: string, projectName?: string | null, options?: { compactLocalPaths?: boolean }) {
  const rawDisplayPath = displayLocalPath(path).trim() || "Project folder";
  const displayPath = options?.compactLocalPaths && isAbsoluteLocalPath(rawDisplayPath)
    ? compactLocalPath(rawDisplayPath)
    : rawDisplayPath;
  return projectName ? `${projectName} / ${displayPath}` : displayPath;
}

/** Shown for an example project's own folder, which isn't a folder on this PC. */
export const EXAMPLE_PROJECT_LOCATION = "Example project, not a folder on this PC";

export function displayLocalPath(path: string) {
  // An example project's internal address (fixture://set/inner/path) is never
  // shown: the path inside the example is, or a plain line for the project itself
  // (first-use review, 27 Nov 2026).
  if (/^fixture:\/\//i.test(path)) {
    return path.replace(/^fixture:\/\/[^/]*\/?/i, "") || EXAMPLE_PROJECT_LOCATION;
  }
  const shown = path
    .replace(/^\\+\?\\UNC\\/i, "\\\\")
    .replace(/^\\+\?\\/i, "");
  // A Windows drive path reads with backslashes, the way File Explorer shows it.
  return /^[A-Za-z]:[\\/]/.test(shown) ? shown.replace(/\//g, "\\") : shown;
}

export function compactLocalPath(path: string, trailingSegments = 2) {
  const displayPath = displayLocalPath(path).replace(/\//g, "\\");
  const normalizedTrailingSegments = Math.max(1, Math.floor(trailingSegments));
  const driveMatch = /^([a-z]:\\)(.*)$/i.exec(displayPath);
  if (driveMatch) {
    const [, root, rest] = driveMatch;
    const segments = rest.split("\\").filter(Boolean);
    if (segments.length <= normalizedTrailingSegments + 1) return displayPath;
    return `${root}...\\${segments.slice(-normalizedTrailingSegments).join("\\")}`;
  }

  const uncMatch = /^(\\\\[^\\]+\\[^\\]+)\\?(.*)$/i.exec(displayPath);
  if (uncMatch) {
    const [, root, rest] = uncMatch;
    const segments = rest.split("\\").filter(Boolean);
    if (segments.length <= normalizedTrailingSegments) return displayPath;
    return `${root}\\...\\${segments.slice(-normalizedTrailingSegments).join("\\")}`;
  }

  const segments = displayPath.split("\\").filter(Boolean);
  if (segments.length <= normalizedTrailingSegments + 1) return displayPath;
  return `...\\${segments.slice(-normalizedTrailingSegments).join("\\")}`;
}

function isAbsoluteLocalPath(path: string) {
  return /^[a-z]:\\/i.test(path) || /^\\\\/.test(path);
}

function fileExtension(name: string) {
  const index = name.lastIndexOf(".");
  if (index <= 0 || index === name.length - 1) return "";
  return name.slice(index + 1);
}

/** A local date-time string for a file timestamp (epoch ms), or "Not known yet" when absent. */
export function formatTimestamp(ms?: number | null) {
  if (ms == null) return "Not known yet";
  const date = new Date(ms);
  if (Number.isNaN(date.getTime())) return "Not known yet";
  return date.toLocaleString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit"
  });
}

export function previewStateLabel(state?: FilePreview["state"]) {
  switch (state) {
    case "ready":
      return "Ready to preview";
    case "blocked":
      return "Hidden to protect private data";
    case "missing":
      return "Not in Code Hangar's list";
    case "unsupported":
      return "Can't show this file";
    default:
      return "No file open";
  }
}

export function previewStateHelp(state?: FilePreview["state"]) {
  switch (state) {
    case "ready":
      return "Code Hangar read this file and can show it. Opening it only reads it.";
    case "blocked":
      return "This file looks private or is protected, so its contents stay hidden. Its name and size still show.";
    case "missing":
      return "This file is still on screen, but it's no longer in Code Hangar's list. It may have moved or been deleted; re-scan the project to check.";
    case "unsupported":
      return "Code Hangar knows this file's name and details, but can't show its text. The file type may not be supported, or reading it failed.";
    default:
      return "Open a file or folder to see it here.";
  }
}

export function protectedZoneHelp(level: string) {
  switch (level) {
    case "no_preview":
      return "contents are never shown, searched or sent to AI";
    case "protected":
      return "contents stay hidden and out of automatic reading";
    default:
      return `protection level ${level}`;
  }
}

// OrphanStatus has no project-doc flag, so the backend reason carries it: both
// hangar-db load_node_orphan_status and the example projects say "priority
// context" for project docs. That phrase is a marker, never shown on screen.
function isPriorityContextStatus(status: OrphanStatus) {
  return status.reason?.toLowerCase().includes("priority context") ?? false;
}

const PROJECT_DOC_LINKS_REASON = "Project docs are never listed under Files with no known links.";

/**
 * The "Files that link here" card in the Details pane, filled in by Check
 * what links here. The words follow the File links glossary: "No known links"
 * is a hint, never a delete list, and a count that isn't known yet is never 0.
 * `tone` is a CSS class (idle / review / ready), not copy.
 */
export function orphanReferenceSummary(previewOpen: boolean, status?: OrphanStatus | null) {
  if (!previewOpen) {
    return {
      state: "No file open",
      tone: "idle",
      countLabel: "not checked yet",
      confidenceLabel: "From Code Hangar’s list",
      reason: "Open a file to check its links."
    };
  }

  if (!status) {
    return {
      state: "Not checked yet",
      tone: "idle",
      countLabel: "not checked yet",
      confidenceLabel: "From Code Hangar’s list",
      reason: "Press Check what links here to find out."
    };
  }

  if (!status.evaluated) {
    // The backend couldn't check yet: the link check is still running, or the
    // file isn't in Code Hangar's list. Nothing is known, so no count and no
    // "Not flagged"; the backend reason says which of the two it is.
    return {
      state: "Can't check yet",
      tone: "idle",
      countLabel: "not known yet",
      confidenceLabel: plainConfidenceLabel(null, "local signal"),
      reason: status.reason?.trim() || "Code Hangar can't check this file's links yet. Try again when the scan finishes."
    };
  }

  const priorityContext = isPriorityContextStatus(status);
  const state = status.isCandidate
    ? "No known links"
    : priorityContext
      ? "Project doc (never flagged)"
      : status.incomingReferences > 0
        ? "Links found"
        : status.protectedOrSensitive
          ? "Private or protected file"
          // Folders, files gone at the last scan and kinds other than media,
          // model and data are never checked, so this is not "nothing found";
          // the backend reason says which one it is.
          : "Not flagged";

  return {
    state,
    tone: status.isCandidate ? "review" : "ready",
    countLabel: String(status.incomingReferences),
    confidenceLabel: status.confidence ? plainConfidenceLabel(status.confidence, "local signal") : "From Code Hangar’s list",
    reason: priorityContext
      ? PROJECT_DOC_LINKS_REASON
      : status.reason?.trim() || "Checked against Code Hangar’s list."
  };
}

/** The status-bar line after Check what links here. */
export function orphanReferenceStatusText(displayName: string, status: OrphanStatus) {
  if (!status.evaluated) {
    const reason = status.reason?.trim();
    return reason ? `${displayName}: ${reason}` : `Code Hangar can't check what links to ${displayName} yet.`;
  }
  if (status.isCandidate) {
    return `Nothing in your projects links to ${displayName}. ${plainConfidenceLabel(status.confidence, "local signal")}. That's a hint, not a reason to delete it.`;
  }
  if (isPriorityContextStatus(status)) {
    return `${displayName} is a project doc, so it's never listed under Files with no known links, even when nothing links to it.`;
  }
  if (status.incomingReferences > 0) {
    return `${status.incomingReferences === 1 ? "1 file" : `${status.incomingReferences} files`} in your projects ${status.incomingReferences === 1 ? "links" : "link"} to ${displayName}.`;
  }
  if (status.protectedOrSensitive) {
    return `${displayName} is private or protected, so it's never listed under Files with no known links.`;
  }
  return `${displayName} isn't the kind of file listed under Files with no known links.`;
}

/**
 * One secondary fact rendered beside a PlanList row's primary name. `warn`
 * segments read as small alert pills (e.g. cross-project links); `tag` segments
 * are muted category chips (e.g. "workflow"); plain segments are muted text.
 */
export type PlanSegment = { text: string; tone?: "warn" | "tag" };

/** A structured PlanList row: one strong primary line plus muted/pill facts. */
export type PlanRow = { primary: string; segments?: PlanSegment[] };

/**
 * Turn a `DanglingAfter` dependent (a file that would break) into a
 * labeled-segment row that keeps every fact of the old `·`-joined string
 * (path → missing path, other project, owning project, workflow). The
 * referrer→target path stays the strong primary; a file in another project
 * becomes a "⚠ in another project" warn pill followed by that project's name;
 * a workflow origin becomes a muted tag. Pure so it can be asserted without a
 * rendering environment.
 */
export function formatDependentRow(item: DanglingAfter): PlanRow {
  const segments: PlanSegment[] = [];
  if (item.crossProject) segments.push({ text: "⚠ in another project", tone: "warn" });
  if (item.crossProject && item.projectName) segments.push({ text: item.projectName });
  if (item.dependencyKind === "workflow") segments.push({ text: "workflow", tone: "tag" });
  if (isAlreadyBrokenLink(item)) {
    const kind = alreadyBrokenKind(item);
    // An unreadable workflow's "target" is the workflow itself: show it once.
    if (kind === "unreadable") return { primary: item.path, segments: [...segments, { text: "links couldn't be read", tone: "tag" }] };
    if (kind === "ambiguous") segments.push({ text: "matches more than one file", tone: "tag" });
  }
  return { primary: `${item.path} → ${item.missingPath}`, segments };
}

/**
 * True for a problem the plan found INSIDE the checked files (hangar-plan
 * `dangling_after`, local rows, which carry the link check's issue kind): cleaning
 * up can't break it. Most are links already broken; a few are links that match more
 * than one file or a workflow whose links couldn't be read (see `alreadyBrokenKind`).
 * A link that WOULD break comes from another file and points into the check: its
 * kind is "markdown_link" or "workflow", or it sits in another project.
 */
export function isAlreadyBrokenLink(item: Pick<DanglingAfter, "crossProject" | "dependencyKind">): boolean {
  return !item.crossProject && item.dependencyKind !== "markdown_link" && item.dependencyKind !== "workflow";
}

/**
 * What a local link-check row means (hangar-db's link check):
 * - "missing": unresolved_markdown_link / missing_model_reference, the target isn't there now;
 * - "ambiguous": ambiguous_markdown_link / ambiguous_model_reference, the target matches several files;
 * - "unreadable": workflow_unparsed / workflow_parse_error, the target is the workflow itself,
 *   whose links Code Hangar couldn't read (too big, unreadable or not valid JSON);
 * - "other": a kind this version doesn't know.
 */
export function alreadyBrokenKind(item: Pick<DanglingAfter, "dependencyKind">): "missing" | "ambiguous" | "unreadable" | "other" {
  switch (item.dependencyKind) {
    case "unresolved_markdown_link":
    case "missing_model_reference":
      return "missing";
    case "ambiguous_markdown_link":
    case "ambiguous_model_reference":
      return "ambiguous";
    case "workflow_unparsed":
    case "workflow_parse_error":
      return "unreadable";
    default:
      return "other";
  }
}

/** One sentence that names both files of a link that would break or is broken already. */
export function dependentSentence(item: DanglingAfter): string {
  if (!isAlreadyBrokenLink(item)) return `Removing ${item.missingPath} would break the link in ${item.path}.`;
  switch (alreadyBrokenKind(item)) {
    case "missing":
      return `${item.path} links to ${item.missingPath}, which isn't there now.`;
    case "ambiguous":
      return `${item.path} links to ${item.missingPath}, which matches more than one file.`;
    case "unreadable":
      return `Code Hangar couldn't read the links in ${item.path}.`;
    default:
      return `Code Hangar found a problem with the link from ${item.path} to ${item.missingPath}.`;
  }
}

/** True when every row of the already-there group is a link whose target is missing. */
export function alreadyBrokenAllMissing(items: ReadonlyArray<Pick<DanglingAfter, "dependencyKind">>): boolean {
  return items.every((item) => alreadyBrokenKind(item) === "missing");
}

/**
 * The group's title. "Links already broken" only when every row is a missing target;
 * otherwise "Link problems already there", since an ambiguous link or an unreadable
 * workflow isn't a broken link (22v review, 27 Nov 2026).
 */
export function alreadyBrokenTitle(items: ReadonlyArray<Pick<DanglingAfter, "dependencyKind">>): string {
  return alreadyBrokenAllMissing(items) ? "Links already broken" : "Link problems already there";
}

/** The group's count in a sentence: "1 link already broken", "3 link problems already there". */
export function alreadyBrokenCountLabel(items: ReadonlyArray<Pick<DanglingAfter, "dependencyKind">>): string {
  const n = items.length;
  return alreadyBrokenAllMissing(items)
    ? `${n} ${n === 1 ? "link" : "links"} already broken`
    : `${n} ${n === 1 ? "link problem" : "link problems"} already there`;
}

/** The note under the already-there group: true for whichever kinds the list holds. */
export function alreadyBrokenNote(items: DanglingAfter[]): string {
  if (items.length === 1) {
    const item = items[0];
    return alreadyBrokenKind(item) === "missing"
      ? `${dependentSentence(item)} It's broken already, so cleaning up doesn't change it.`
      : `${dependentSentence(item)} It's inside the checked files, so cleaning up doesn't break a link because of it.`;
  }
  if (items.every((item) => alreadyBrokenKind(item) === "missing")) {
    return "Each file links to a file that isn't there now (file → the missing file). They're broken already, so cleaning up doesn't change them.";
  }
  return "Each row is a link inside the checked files that is broken already, matches more than one file, or sits in a workflow Code Hangar couldn't read. Cleaning up doesn't break a link because of them.";
}

/** Wrap a plain "primary" string (no secondary facts) as a PlanRow. */
function textRow(primary: string): PlanRow {
  return { primary };
}

function PlanRowItem({ row }: { row: PlanRow }) {
  const segments = row.segments ?? [];
  return (
    <>
      <strong>{row.primary}</strong>
      {segments.length ? (
        <span className="plan-row-facts">
          {segments.map((segment, index) => (
            <span
              key={`${segment.text}-${index}`}
              className={segment.tone === "warn" ? "plan-row-pill warn" : segment.tone === "tag" ? "plan-row-tag" : "plan-row-fact"}
            >
              {segment.text}
            </span>
          ))}
        </span>
      ) : null}
    </>
  );
}

export function textMentionsDependencyCache(value: string) {
  const haystack = value
    .replaceAll("\\", "/")
    .toLowerCase();
  return haystack.startsWith(".local/cargo/registry/")
    || haystack.includes(" .local/cargo/registry/")
    || haystack.includes("/.local/cargo/registry/")
    || haystack.startsWith(".cargo/registry/")
    || haystack.includes(" .cargo/registry/")
    || haystack.includes("/.cargo/registry/")
    || haystack.startsWith(".venv/")
    || haystack.includes("/.venv/")
    || haystack.startsWith("venv/")
    || haystack.includes("/venv/")
    || haystack.startsWith("site-packages/")
    || haystack.includes("/site-packages/")
    || haystack.startsWith("dist-packages/")
    || haystack.includes("/dist-packages/")
    || haystack.startsWith("node_modules/")
    || haystack.includes("/node_modules/")
    || haystack.startsWith(".pnpm/")
    || haystack.includes("/.pnpm/")
    || haystack.startsWith("vendor/")
    || haystack.includes("/vendor/")
    || haystack.startsWith("vendors/")
    || haystack.includes("/vendors/");
}

function isDependencyCacheRow(row: PlanRow) {
  return textMentionsDependencyCache([row.primary, ...(row.segments ?? []).map((segment) => segment.text)].join(" "));
}

/**
 * Split plan rows into the direct list and the rows that physically live inside a
 * dependency cache (node_modules, .cargo/registry, vendor, …). The cache rows are
 * the F7 noise win — kept OUT of the main list — but they are NOT dropped: the
 * caller renders them in a collapsed, expandable subsection so a sensitive file
 * inside a cache stays reachable (zero information loss). When nothing lives in a
 * cache, `rows` is the original list unchanged and `cacheRows` is empty.
 */
export function groupPlanRowsForDisplay(rows: PlanRow[]): { rows: PlanRow[]; cacheRows: PlanRow[] } {
  const cacheRows: PlanRow[] = [];
  const directRows: PlanRow[] = [];
  for (const row of rows) {
    if (isDependencyCacheRow(row)) cacheRows.push(row);
    else directRows.push(row);
  }
  if (!cacheRows.length) return { rows, cacheRows };
  return { rows: directRows, cacheRows };
}

/**
 * A titled, count-pilled subsection listing plan facts as labeled rows. `items`
 * may be structured `PlanRow`s or plain strings (wrapped as primary-only rows).
 * Long lists reuse the shared "Show next N" / "First N of M" pagination. When a
 * list is empty because the target is genuinely clean, pass `cleanNote` for a
 * quiet green ✓ line instead of the neutral `empty` note.
 */
export function PlanList({ title, note, empty, items, help, cleanNote }: { title: string; note: string; empty: string; items: Array<PlanRow | string>; help: string; cleanNote?: string }) {
  const visibleLimit = 6;
  const panelLimit = 20;
  const rows: PlanRow[] = items.map((item) => (typeof item === "string" ? textRow(item) : item));
  const { rows: displayRows, cacheRows } = groupPlanRowsForDisplay(rows);
  const visibleItems = displayRows.slice(0, visibleLimit);
  const hiddenItems = displayRows.slice(visibleLimit, panelLimit);
  // Cache rows never vanish: they are collapsed by default (the F7 noise win) but
  // remain fully reachable when the group is expanded. They page through the same
  // panel limit so a huge cache does not flood the expanded view.
  const cacheItems = cacheRows.slice(0, panelLimit);
  return (
    <div className="plan-subsection" data-help={help}>
      <div className="plan-subsection-head">
        <h3>{title}</h3>
        <span>{rows.length}</span>
      </div>
      <p className="plan-subsection-note">{note}</p>
      {rows.length ? (
        <>
          {displayRows.length ? (
            <ul className="plan-list">
              {visibleItems.map((row, index) => (
                <li key={`${title}-${index}`}>
                  <PlanRowItem row={row} />
                </li>
              ))}
            </ul>
          ) : null}
          {hiddenItems.length ? (
            <details className="plan-list-more">
              <summary data-help={`Show the next ${hiddenItems.length} items in this size group.`}>Show next {hiddenItems.length}</summary>
              <ul className="plan-list">
                {hiddenItems.map((row, index) => (
                  <li key={`${title}-more-${index}`}>
                    <PlanRowItem row={row} />
                  </li>
                ))}
              </ul>
            </details>
          ) : null}
          {cacheRows.length ? (
            <details className="plan-list-more plan-list-cache-group">
              <summary data-help="Show the items inside package caches, such as node_modules. They can usually be downloaded again, but other projects may share them.">Inside package caches ({cacheRows.length})</summary>
              <ul className="plan-list">
                {cacheItems.map((row, index) => (
                  <li key={`${title}-cache-${index}`}>
                    <PlanRowItem row={row} />
                  </li>
                ))}
              </ul>
              {cacheRows.length > panelLimit ? (
                <p className="muted result-empty">Showing the first {panelLimit} of {cacheRows.length}.</p>
              ) : null}
            </details>
          ) : null}
        </>
      ) : cleanNote ? (
        <p className="plan-clean-note"><span className="plan-clean-check" aria-hidden="true">✓</span>{cleanNote}</p>
      ) : (
        <p className="muted result-empty">{empty}</p>
      )}
      {cacheRows.length ? <p className="muted result-empty">{cacheRows.length} of {rows.length} items are inside package caches. They&apos;re grouped only to make the list easier to read.</p> : null}
      {displayRows.length > panelLimit ? <p className="muted result-empty">Showing the first {panelLimit} of {displayRows.length}.</p> : null}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Light-dopamine motion primitives.
//
// Design intent: subtle, fast, consistent micro-feedback — feedback, not party.
// The pure helpers (`countUpEasing`, `computeCountUpValue`, `prefersReducedMotion`)
// are exported so they can be unit-tested in the node test environment, which
// has no DOM to render React into.
// ---------------------------------------------------------------------------

/** Duration of the count-up sweep. Kept just under the "numbers may take ~600ms" ceiling. */
export const COUNT_UP_DURATION_MS = 600;

/** Cubic ease-out — matches the CSS `--ease-out` curve's feel for numeric count-ups. */
export function countUpEasing(progress: number): number {
  const clamped = progress <= 0 ? 0 : progress >= 1 ? 1 : progress;
  return 1 - Math.pow(1 - clamped, 3);
}

/**
 * The integer a count-up should display at `elapsedMs` while animating from
 * `from` to `to` over `durationMs`. Pure and deterministic so the easing curve
 * and endpoints can be asserted without a rendering environment.
 */
export function computeCountUpValue(from: number, to: number, elapsedMs: number, durationMs: number = COUNT_UP_DURATION_MS): number {
  if (durationMs <= 0 || elapsedMs >= durationMs) return to;
  if (elapsedMs <= 0) return from;
  const eased = countUpEasing(elapsedMs / durationMs);
  return Math.round(from + (to - from) * eased);
}

export function countUpInitialValue(value: number, startFrom?: number): number {
  return startFrom != null && startFrom < value ? startFrom : value;
}

/**
 * Whether motion should be suppressed for the current environment. Reads the
 * OS-level `prefers-reduced-motion` media query, guarding for the node test /
 * SSR case where `window.matchMedia` is unavailable. An explicit `override`
 * (from the in-app appearance setting) always wins when provided.
 */
export function prefersReducedMotion(override?: boolean): boolean {
  if (override != null) return override;
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  try {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

/**
 * Brings a result that just appeared into view, so the person sees it after a
 * dialog closes. Smooth unless motion is reduced in Windows or in Code Hangar.
 */
export function revealResult(element: Pick<HTMLElement, "scrollIntoView" | "closest"> | null | undefined): void {
  if (!element) return;
  const appReducesMotion = element.closest('[data-reduce-motion="true"]') !== null;
  element.scrollIntoView({
    block: "nearest",
    behavior: prefersReducedMotion(appReducesMotion ? true : undefined) ? "auto" : "smooth"
  });
}

/** How long the confirmation pulse stays before fading itself out. */
export const SUCCESS_PULSE_MS = 1500;

/**
 * The middle rung of the feedback ladder: in place > pulse > moment.
 *
 * For an action that is small, reversible, and leaves nothing visible behind —
 * saving a note, flipping a setting — neither of the other two rungs fits. There
 * is no result on screen to speak for itself, and a card sliding in from the
 * corner to announce "note saved" is the kind of fuss this app is meant not to
 * make. A brief tick next to the control you just used is the whole message.
 *
 * It removes itself. Nothing has to remember to clear it, which is what lets it
 * be used freely at the point of action.
 *
 * This component existed once before and was deleted, correctly, because nothing
 * used it: it was written in July and never wired to a surface. See
 * `feedback-ladder.test.ts`, which now fails if it goes unused again — the
 * deletion was never the mistake, not noticing for two months was.
 */
export function SuccessPulse({
  label = "Done",
  reduceMotion,
  onDone
}: {
  label?: string;
  reduceMotion?: boolean;
  onDone?: () => void;
}) {
  const reduce = prefersReducedMotion(reduceMotion);
  const [visible, setVisible] = useState(true);
  const doneRef = useRef(onDone);
  doneRef.current = onDone;

  useEffect(() => {
    if (typeof window === "undefined") return;
    const timer = window.setTimeout(() => {
      setVisible(false);
      doneRef.current?.();
    }, SUCCESS_PULSE_MS);
    return () => window.clearTimeout(timer);
  }, []);

  if (!visible) return null;
  return (
    <span className="success-pulse" data-reduce-motion={reduce ? "true" : "false"} role="status" aria-live="polite">
      <span className="success-pulse-check" aria-hidden="true">✓</span>
      <span className="success-pulse-label">{label}</span>
    </span>
  );
}

/**
 * A number that animates from a lower value up to `value` with ease-out on
 * mount and whenever the value increases (a small "the dashboard came alive"
 * moment). Decreases and reduced-motion snap instantly to the final value.
 */
export function CountUp({
  value,
  reduceMotion,
  format,
  className,
  startFrom,
  announceFinal
}: {
  value: number;
  reduceMotion?: boolean;
  format?: (value: number) => string;
  className?: string;
  startFrom?: number;
  /**
   * Inside a live region: the moving digits are hidden from screen readers and
   * the final value is read once, so an announcement never lists the numbers
   * the animation passes through.
   */
  announceFinal?: boolean;
}) {
  const reduce = prefersReducedMotion(reduceMotion);
  const initialValue = countUpInitialValue(value, startFrom);
  const [display, setDisplay] = useState(initialValue);
  const fromRef = useRef(initialValue);
  const frameRef = useRef<number | null>(null);

  useEffect(() => {
    const from = fromRef.current;
    // Snap instantly for reduced motion, equal targets, or a decrease
    // (counting down reads as an error state, not an accomplishment).
    if (reduce || from === value || value < from) {
      fromRef.current = value;
      setDisplay(value);
      return;
    }
    if (typeof window === "undefined" || typeof window.requestAnimationFrame !== "function") {
      fromRef.current = value;
      setDisplay(value);
      return;
    }
    const start = performance.now();
    const step = (now: number) => {
      const elapsed = now - start;
      setDisplay(computeCountUpValue(from, value, elapsed));
      if (elapsed < COUNT_UP_DURATION_MS) {
        frameRef.current = window.requestAnimationFrame(step);
      } else {
        fromRef.current = value;
      }
    };
    frameRef.current = window.requestAnimationFrame(step);
    return () => {
      if (frameRef.current != null) window.cancelAnimationFrame(frameRef.current);
      fromRef.current = value;
    };
  }, [value, reduce]);

  const shown = reduce ? value : display;
  const text = format ? format(shown) : shown.toLocaleString();
  if (!announceFinal) return <span className={className}>{text}</span>;
  const finalText = format ? format(value) : value.toLocaleString();
  return (
    <span className={className}>
      <span aria-hidden="true">{text}</span>
      <span className="visually-hidden">{finalText}</span>
    </span>
  );
}
