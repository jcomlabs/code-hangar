import type { MouseEvent, PointerEvent as ReactPointerEvent } from "react";

import type { FileEditPreview, NavItem } from "../../types";
import type { RewriteTarget } from "../RewriteDialog";

/** What opens once editing is turned on, so turning it on continues the task
 * that asked for it instead of leaving the person to find the button again. */
export type ChangeUnlockNext =
  | { kind: "mode"; mode: "edit" | "values" }
  | { kind: "rewrite"; target: RewriteTarget; fileName: string }
  | { kind: "draft"; projectId: number; nodeId: number; mode: "edit" | "values"; displayName: string };

export type ProjectView = "context" | "recap" | "files" | "space" | "connections" | "sessions";
// Re-exported from the shared types so there is a single PreviewMode definition (incl. the
// frontend-only "edit" and "values" views); api.ts maps both to "source" at the backend boundary.
export type { PreviewMode } from "../../types";

// File-tree sorting. `key` picks the property; `dir` the direction. The "default"
// key means the curated inventory order (context files first, then by priority) —
// the off-state you return to after cycling a sort pill, so `dir` is ignored there.
export type TreeSortKey = "default" | "name" | "date" | "size";
export type TreeSortDir = "asc" | "desc";
export interface TreeSort {
  key: TreeSortKey;
  dir: TreeSortDir;
}
// Natural first-press direction per key: names read A→Z, but dates and sizes are
// most useful newest/biggest-first.
export const DEFAULT_TREE_SORT_DIR: Record<Exclude<TreeSortKey, "default">, TreeSortDir> = {
  name: "asc",
  date: "desc",
  size: "desc"
};
export const DEFAULT_TREE_SORT: TreeSort = { key: "default", dir: "desc" };

// Everything the Edit toggle + in-pane editor need, bundled so it threads as one prop.
export interface EditorBinding {
  /** Whether this file is editable in this edition (Local/Connector, text, not truncated/sensitive).
   * The read-only file tools (compare previous versions, quick check) use the same gate. */
  available: boolean;
  /** The editable buffer; null when not currently editing. */
  draft: string | null;
  /** Frozen bytes from when this draft began; a later preview refresh is not a new baseline. */
  baseline?: string | null;
  saving: boolean;
  /** Unsaved changes vs the on-disk baseline. */
  dirty: boolean;
  /** A prior Save can be reverted on disk. */
  canUndo: boolean;
  onChange: (value: string) => void;
  /** Applies the exact draft represented by the reviewed after-hash. */
  onSave: (reviewedAfterHash: string) => Promise<boolean>;
  onRevert: () => void;
  onUndo: () => void;
  /** Reviews the draft somewhere other than a catalog file (Viewer files are reviewed by path). */
  review?: (draft: string, baseline: string) => Promise<FileEditPreview>;
  /** Why Edit text is off right now, shown on a disabled button instead of hiding it. */
  pendingReason?: string | null;
  /** Shown after a save with an Undo button, where What changed isn't available. */
  savedNotice?: string | null;
  /** What happens to unsaved changes, where it differs from project files
   * (Viewer keeps them as a draft that survives closing Code Hangar). */
  draftNote?: string | null;
  /**
   * Offered when Review change finds the file changed on disk under unsaved
   * edits: make the person's edits in the file's current text (a three-way
   * apply), as an unsaved change bound to that text's hash. Nothing is applied
   * on a conflict. Absent where the editor can't rebind its draft.
   */
  applyOnTopOfDisk?: () => Promise<ApplyOnTopResult>;
}

/** What "Apply my changes on top of the file as it is now" ended with, in words for the person. */
export interface ApplyOnTopResult {
  applied: boolean;
  message: string;
}

export interface OpenTab {
  nodeId: number;
  projectId: number;
  label: string;
  path: string;
}

export interface TreePage {
  items: NavItem[];
  total: number;
  hasMore: boolean;
  nextOffset?: number;
  /** Reveal-only rows are not a completed native page. */
  loaded?: boolean;
  /** Explicitly revealed rows survive an overlapping first-page response. */
  revealedIds?: number[];
  /** A failed read is not an empty folder; retain a retry at the native offset. */
  error?: string;
}

export interface TabStripProps {
  tabs: OpenTab[];
  activeNodeId: number | null;
  draggedTabNodeId: number | null;
  tabDropTargetNodeId: number | null;
  showTabMenu: (tab: OpenTab, event: MouseEvent<HTMLElement>) => void;
  suppressNextTabClick: () => boolean;
  openNode: (nodeId: number) => void;
  startTabPointerDrag: (tab: OpenTab, event: ReactPointerEvent<HTMLButtonElement>) => void;
  closeTab: (nodeId: number) => void;
}
