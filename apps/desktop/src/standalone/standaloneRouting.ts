// Pure routing rules for files and folders opened from outside Code Hangar.
// Nothing here reads or writes anything; App.tsx and the Viewer ask these
// functions where a request goes, so the rules can be tested on their own.
// Rules only the Viewer document views use are in viewerDocumentRules.ts.
import type { OpenTargetInspection, ShellOpenMode } from "../types";

/**
 * A file's identity in Viewer: its exact path, with only the spelling that
 * never names another file evened out (`\` or `/`, the `\\?\` prefix, a
 * trailing separator, the drive letter's case). Letter case elsewhere is
 * kept: a folder that tells case apart holds `Notas.md` and `notas.md` as two
 * files, and one must never be shown, edited or saved as the other.
 */
export function viewerPathKey(path: string): string {
  return path
    .replace(/\\/g, "/")
    .replace(/^\/\/\?\/UNC\//i, "//")
    .replace(/^\/\/\?\//i, "")
    .replace(/\/+$/g, "")
    .replace(/^([a-z]):/i, (drive: string) => drive.toLowerCase());
}

/**
 * Paths that may be one file: equal apart from letter case. Used only where
 * treating two files as one is harmless or more careful (which tab another
 * Viewer tab could share a kept draft with, a project hand-off, whether a
 * chosen folder holds the file), never as a file's identity.
 */
export function viewerPathFoldKey(path: string): string {
  return viewerPathKey(path).toLocaleLowerCase();
}

/**
 * A file's identity as the backend read it from the opened handle (volume,
 * file ID and the final path with each name as it is on disk), or null when it
 * isn't known. Equal keys are one file: two spellings of it share one tab.
 * Two names of a hard-linked file keep two (their final paths differ).
 */
export function viewerIdentityKey(identity: { finalPath?: string | null; volumeSerial?: string | null; fileId?: string | null } | null | undefined): string | null {
  if (!identity?.finalPath || !identity.volumeSerial || !identity.fileId) return null;
  return `${identity.volumeSerial.toUpperCase()}:${identity.fileId.toUpperCase()}|${viewerPathKey(identity.finalPath)}`;
}

export function viewerFileName(path: string): string {
  const trimmed = path.replace(/[\\/]+$/g, "");
  return trimmed.split(/[\\/]/).at(-1) || trimmed || path;
}

/** The folder that holds a file; the link scope when one file was opened. */
export function viewerParentFolder(path: string): string {
  const trimmed = path.replace(/[\\/]+$/g, "");
  const index = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  if (index < 0) return trimmed;
  const parent = trimmed.slice(0, index);
  // "C:" alone is the current folder on that drive, not its root.
  return /^[a-z]:$/i.test(parent) ? `${parent}\\` : parent;
}

/** Where a request goes once the project list has been checked. */
export type ViewerRoute =
  /** It's inside one of your projects: open it there, exactly as that project is. */
  | "project"
  /** An unknown file: read it in Viewer, nothing added. */
  | "viewer"
  /** An unknown folder: ask Read it in Viewer, Add it as a project or Pick the folder. */
  | "ask";

export function inspectedRoute(inspection: Pick<OpenTargetInspection, "knownProjectRoot" | "targetKind">): ViewerRoute {
  if (inspection.knownProjectRoot) return "project";
  return inspection.targetKind === "file" ? "viewer" : "ask";
}

/**
 * Where the first frame goes before the project list is open. A file is read
 * straight away in Viewer, but marked unresolved: until the list says whether
 * it belongs to a project, Viewer offers neither editing nor adding its folder.
 */
export type FirstFrameRoute = "viewer-unresolved" | "wait";

export function coldStartRoute(firstFrameAvailable: boolean): FirstFrameRoute {
  return firstFrameAvailable ? "viewer-unresolved" : "wait";
}

/** What an unknown folder's choice does. */
export type FolderChoiceRoute = "viewer-folder" | "add-and-scan" | "cancel";

export function folderChoiceRoute(choice: Exclude<ShellOpenMode, "known"> | "cancel"): FolderChoiceRoute {
  if (choice === "viewer") return "viewer-folder";
  if (choice === "cancel") return "cancel";
  return "add-and-scan";
}

/**
 * A batch of paths from one Explorer event all get a visible result. Only focus
 * follows the latest request. A request superseded by a batch-mate still opens
 * (in the background); one superseded by a later event or by the person's own
 * navigation doesn't take over the screen.
 */
export type BatchOwnership = "foreground" | "background" | "superseded";

export function batchOwnership(
  sequence: number,
  latestSequence: number,
  batchId: number,
  latestBatchId: number,
  personNavigatedAway: boolean
): BatchOwnership {
  if (personNavigatedAway) return "superseded";
  if (sequence === latestSequence) return "foreground";
  return batchId === latestBatchId ? "background" : "superseded";
}

/** A known project that is paused keeps its setting: it's opened, never scanned. */
export function openedProjectStatus(fileName: string, projectName: string, scanPaused: boolean): string | null {
  if (!scanPaused) return null;
  return `${fileName} is open. ${projectName} is paused, so Code Hangar didn't scan it. Resume it in Settings › Project folders to update its list.`;
}

/** The context file a folder opens on, such as README.md, AGENTS.md or CLAUDE.md. */
export function viewerStartingFile<T extends { kind: string; openable: boolean; contextPriority?: number | null; name: string }>(entries: readonly T[]): T | null {
  let best: T | null = null;
  for (const entry of entries) {
    if (entry.kind !== "file" || !entry.openable || entry.contextPriority == null || entry.contextPriority > -85) continue;
    if (!best || (entry.contextPriority ?? 0) < (best.contextPriority ?? 0)
      || (entry.contextPriority === best.contextPriority && entry.name.localeCompare(best.name) < 0)) {
      best = entry;
    }
  }
  return best;
}

/**
 * Asked before Viewer closes over changes not kept as a draft. With `names`
 * (viewerUnkeptNames) it names the files, like closing one tab does; a long
 * list names the first three and counts the rest.
 */
export function viewerExitQuestion(count: number, names: readonly string[] = []): string {
  if (names.length === count && count > 0) {
    if (count === 1) return `Close Viewer and discard your unsaved changes to ${names[0]}? The file on disk stays as it is.`;
    const shown = names.slice(0, 3);
    const rest = count - shown.length;
    const list = rest > 0
      ? `${shown.join(", ")} and ${rest} more ${rest === 1 ? "file" : "files"}`
      : `${shown.slice(0, -1).join(", ")} and ${shown[shown.length - 1]}`;
    return `Close Viewer and discard your unsaved changes to ${list}? The files on disk stay as they are.`;
  }
  return `Close Viewer and discard your unsaved changes to ${count} ${count === 1 ? "file" : "files"}? The files on disk stay as they are.`;
}

export const VIEWER_CLOSED_STATUS = "Viewer closed. Nothing was added to your projects.";

/** The status line while a file or folder is open in Viewer, so an older message never lingers. */
export function viewerOpenStatus(path: string): string {
  return `${viewerFileName(path)} is open in Viewer. Nothing is scanned or added to your projects.`;
}

/** Opening a project draft while Viewer holds unsaved changes the person chose to keep. */
export const VIEWER_DRAFTS_BLOCK_PROJECT_DRAFT = "Save or discard your changes in Viewer first. Your project change is still in the unsaved list.";

/** A project file shown before Code Hangar added it to its list: Edit text waits, and says why. */
export function projectEditPendingReason(projectPaused: boolean): string {
  return projectPaused
    ? "This project is paused, so Code Hangar hasn't added this file to its list. Resume the project to edit it here."
    : "Edit text turns on once Code Hangar adds this file to its list. That happens when the project finishes scanning.";
}

/** A shell-opened path turned out to be in a project while Viewer holds unsaved changes to it. */
export function viewerHandOffQuestion(name: string | readonly string[], project: string): string {
  const names = typeof name === "string" ? [name] : name;
  if (names.length > 1) {
    return `${names.join(" and ")} have changes in Viewer that aren't saved, and they're in your project ${project}. Discard those changes and open the file in its project?`;
  }
  return `${names[0] ?? ""} has changes in Viewer that aren't saved, and it's in your project ${project}. Discard those changes and open it in its project?`;
}

/** The person kept their Viewer changes: the file is in a project, so it is saved only there. */
export function viewerHandOffKept(name: string, project: string): string {
  return `Kept your changes to ${name} in Viewer. It's in your project ${project}, so Code Hangar saves it only there: copy your text, then open the file in its project.`;
}
