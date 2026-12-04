// The Viewer's editing commands. They load with the Viewer screen and the
// Settings card, never with the first screen. Every one is path-based and none
// adds anything to Code Hangar's list.
import { hasTauriRuntime, optionalCommand } from "../api";
import type { EditSnapshotComparison, FileEditPreview } from "../types";
import { standaloneApi, viewerCommand, VIEWER_READ_ONLY_EDITION } from "./standaloneApi";
import type {
  StandaloneDraft,
  StandaloneOldCopy,
  StandaloneOldCopyLocation,
  StandaloneSaveResult,
  StandaloneVersion,
  StandaloneVersionsSummary,
  StandaloneViewerSettings
} from "./standaloneTypes";

export const standaloneEditApi = {
  review: (path: string, content: string, expectedHash: string) =>
    viewerCommand<FileEditPreview>("standalone_review", { path, content, expectedHash }, VIEWER_READ_ONLY_EDITION),
  /**
   * The real save: after review, into the file, keeping the text from before as an old copy (`notas.old.md`).
   * `draftSavedAt` is the stamp of the kept draft this Viewer read and continued, or last kept itself:
   * only that draft is deleted by the save. Null keeps any draft there.
   */
  save: (path: string, content: string, expectedHash: string, reviewedAfterHash: string, draftSavedAt: string | null) =>
    viewerCommand<StandaloneSaveResult>("standalone_save", { path, content, expectedHash, reviewedAfterHash, draftSavedAt }, VIEWER_READ_ONLY_EDITION),
  /** The old copies of the file (`notas.old.md`, `notas.old.old.md`, …), newest first: in Code Hangar's folder, then next to the file. */
  oldCopies: (path: string) =>
    viewerCommand<StandaloneOldCopy[]>("standalone_old_copies", { path }, VIEWER_READ_ONLY_EDITION),
  oldCopyCompare: (path: string, depth: number, oldHash: string, location?: StandaloneOldCopyLocation | null) =>
    viewerCommand<EditSnapshotComparison>("standalone_old_copy_compare", { path, depth, oldHash, location: location ?? null }, VIEWER_READ_ONLY_EDITION),
  /** Puts an old copy's text back into the file; the text it replaces becomes the newest old copy. */
  oldCopyRestore: (path: string, depth: number, oldHash: string, expectedHash: string, location?: StandaloneOldCopyLocation | null) =>
    viewerCommand<StandaloneSaveResult>("standalone_old_copy_restore", { path, depth, oldHash, expectedHash, location: location ?? null }, VIEWER_READ_ONLY_EDITION),
  /** Opens this file's folder in Code Hangar's old copies folder in File Explorer. The backend works out the folder from the file's path. */
  oldCopiesFolderOpen: (path: string) =>
    viewerCommand<void>("standalone_old_copies_folder_open", { path }, VIEWER_READ_ONLY_EDITION),
  /** The Viewer's settings; null in an edition that only reads. */
  viewerSettings: (): Promise<StandaloneViewerSettings | null> => hasTauriRuntime()
    ? optionalCommand<StandaloneViewerSettings | null>("standalone_viewer_settings", undefined, async () => null)
    : Promise.resolve(null),
  setKeepOldCopyNextToFile: (on: boolean) =>
    viewerCommand<StandaloneViewerSettings>("standalone_set_keep_old_copy_next_to_file", { on }, VIEWER_READ_ONLY_EDITION),
  /** Soft save: keeps the text being edited in Code Hangar's data folder. The file itself is never touched. */
  draftSave: (path: string, baseHash: string, text: string) =>
    viewerCommand<string>("standalone_draft_save", { path, baseHash, text }, VIEWER_READ_ONLY_EDITION),
  draftRead: (path: string) =>
    viewerCommand<StandaloneDraft | null>("standalone_draft_read", { path }, VIEWER_READ_ONLY_EDITION),
  draftDiscard: (path: string) =>
    viewerCommand<boolean>("standalone_draft_discard", { path }, VIEWER_READ_ONLY_EDITION),
  /** "Continue this draft anyway": moves a draft kept under the drive letter (an earlier layout) to this file's drive. */
  draftContinueOlder: (path: string) =>
    viewerCommand<StandaloneDraft>("standalone_draft_continue_older", { path }, VIEWER_READ_ONLY_EDITION),
  /** Deletes the draft kept under the drive letter (an earlier layout), only when the person asks. */
  draftDeleteOlder: (path: string) =>
    viewerCommand<boolean>("standalone_draft_delete_older", { path }, VIEWER_READ_ONLY_EDITION),
  /** Previous versions an older Code Hangar kept in its own data folder. */
  versions: (path: string) =>
    viewerCommand<StandaloneVersion[]>("standalone_versions", { path }, VIEWER_READ_ONLY_EDITION),
  versionCompare: (path: string, versionId: string) =>
    viewerCommand<EditSnapshotComparison>("standalone_version_compare", { path, versionId }, VIEWER_READ_ONLY_EDITION),
  versionRestore: (path: string, versionId: string, expectedHash: string) =>
    viewerCommand<StandaloneSaveResult>("standalone_version_restore", { path, versionId, expectedHash }, VIEWER_READ_ONLY_EDITION),
  versionDelete: (path: string, versionId?: string | null) =>
    viewerCommand<number>("standalone_version_delete", { path, versionId: versionId ?? null }, VIEWER_READ_ONLY_EDITION),
  interruptedKeep: (path: string) =>
    viewerCommand<void>("standalone_interrupted_keep", { path }, VIEWER_READ_ONLY_EDITION),
  versionsSummary: (): Promise<StandaloneVersionsSummary | null> => hasTauriRuntime()
    ? optionalCommand<StandaloneVersionsSummary | null>("standalone_versions_summary", undefined, async () => null)
    : Promise.resolve(null),
  versionsEraseAll: () =>
    viewerCommand<number>("standalone_versions_erase_all", undefined, VIEWER_READ_ONLY_EDITION)
};

export type StandaloneEditCommands = typeof standaloneEditApi;

/** Every Viewer command: the default for the Viewer screen and its cards. */
export const viewerApi = { ...standaloneApi, ...standaloneEditApi };
