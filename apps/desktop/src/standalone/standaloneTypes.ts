// Shapes of the Viewer commands (crates/hangar-api/src/standalone_doc.rs).
// The Viewer reads and edits files outside your projects without writing
// anything to Code Hangar's list: every command here is path-based.
import type { FilePreview } from "../types";

/** A preview that may carry the text encoding the backend decoded it with. */
export type EncodedFilePreview = FilePreview & { textEncoding?: TextEncoding | string | null };

/** `windows-<code page>` is this PC's own ANSI code page (`windows-1252` on a Western European PC). */
export type TextEncoding = "utf-8" | "utf-8-bom" | "utf-16le" | "utf-16be" | "windows-1252" | `windows-${number}` | "not-utf-8";

export interface LineEndingCounts {
  crlf: number;
  lf: number;
  cr: number;
}

export interface StandaloneFacts {
  encoding?: TextEncoding | string | null;
  lineEndings?: LineEndingCounts | null;
  sizeBytes?: number | null;
  readOnlyAttribute?: boolean;
  /** How many other names (hard links) the same file has. */
  otherNames?: number;
}

export interface StandaloneInterruptedSave {
  /** A save by an older Code Hangar: the previous version it kept in its data folder. */
  versionId?: string | number | null;
  startedAt: string;
  currentHash?: string | null;
  /** The old copy holding the text from before (`notas.old.md`), its depth (1) and where its chain is. */
  oldCopyPath?: string | null;
  oldCopyDepth?: number | null;
  oldCopyLocation?: StandaloneOldCopyLocation | null;
  /** blake3 of the text from before that save; putting the old copy back binds to it. */
  beforeHash?: string | null;
  /**
   * Recorded by an earlier Code Hangar under the drive letter, before it told
   * drives apart: it may be about another drive that used the same letter.
   */
  olderLayout?: boolean;
}

/**
 * Which file a path opened, read by the backend from the opened handle. Two
 * spellings of one file (`notas.md`, `NOTAS.MD` in a folder that doesn't tell
 * letter case apart) give the same identity; `Notas.md` and `notas.md` in a
 * folder that does are two files with two identities.
 */
export interface StandaloneFileIdentity {
  /** The path Windows gives the opened file, each name as it is on disk. */
  finalPath: string;
  volumeSerial: string;
  fileId: string;
  /**
   * Whether Code Hangar keeps this file's kept draft under its exact letter
   * case (a folder on the way tells case apart): the same decision the draft
   * key makes. False or missing: spellings that differ only in letter case
   * share one kept draft, so their tabs count as maybe one file.
   */
  caseSensitiveFolder?: boolean | null;
}

export interface StandaloneDocument {
  /** Missing from an older backend, or when Windows couldn't say. */
  identity?: StandaloneFileIdentity | null;
  inputPath: string;
  /** The file's own folder; the link scope when a file was opened. */
  folder: string;
  preview: EncodedFilePreview;
  /** blake3 of the exact bytes; only for a complete, ready file in an editable encoding. */
  contentHash?: string | null;
  facts?: StandaloneFacts | null;
  editable: boolean;
  notEditableReason?: string | null;
  interruptedSave?: StandaloneInterruptedSave | null;
}

export type StandaloneEntryKind = "folder" | "file" | "link";

export interface StandaloneFolderEntry {
  name: string;
  relativePath: string;
  path: string;
  kind: StandaloneEntryKind;
  openable: boolean;
  expandable: boolean;
  reason?: string | null;
  sizeBytes?: number | null;
  modifiedAt?: string | null;
  markdown?: boolean;
  contextPriority?: number | null;
}

export interface StandaloneFolderListing {
  root: string;
  relativePath?: string | null;
  path?: string;
  entries: StandaloneFolderEntry[];
  hiddenCount: number;
  truncated: boolean;
}

export interface StandaloneLinkTarget {
  path: string;
  kind: "file" | "folder";
  relativePath?: string | null;
  fragment?: string | null;
  /** For a file: which file it is, so a link to the shown document spelled another way scrolls it. */
  identity?: StandaloneFileIdentity | null;
}

export interface StandaloneProjectSuggestion {
  knownProjectRoot?: string | null;
  suggestedRoot?: string | null;
  broadFolder?: string | null;
}

export interface StandaloneSaveResult {
  /** blake3 of the file's bytes now: the next edit binds to it. */
  afterHash: string;
  message?: string | null;
  /** The old copy that now holds the text from before. */
  oldCopyPath?: string | null;
  oldCopyName?: string | null;
  /** blake3 of that copy: Undo last change binds to it. */
  oldCopyHash?: string | null;
  /** Where that copy is. */
  oldCopyLocation?: StandaloneOldCopyLocation | null;
  /**
   * Set when "Keep the old copy next to the file" is on but the file is in a
   * folder AI tools load by themselves, so its copy went to Code Hangar's folder.
   */
  oldCopyNote?: string | null;
  /**
   * Set by a real save when the file still has a draft kept in Code Hangar:
   * one the Viewer hadn't read or continued, or that changed since. The save
   * never deletes it; the Viewer reads it again.
   */
  draftKept?: boolean;
}

/**
 * Where a chain of old copies is: Code Hangar's own old copies folder (the
 * default, kept per drive), the same folder as an earlier Code Hangar laid it
 * out by drive letter (`appFolderEarlier`: two drives that used one letter
 * share it), or next to the file (the Settings switch, or an earlier version).
 */
export type StandaloneOldCopyLocation = "appFolder" | "appFolderEarlier" | "nextToFile";

/** The Viewer's own settings, kept in Code Hangar's data folder. */
export interface StandaloneViewerSettings {
  /** "Keep the old copy next to the file" (off by default). */
  keepOldCopyNextToFile: boolean;
}

/** One old copy of a Viewer file: `notas.old.md` is depth 1 of its chain, `notas.old.old.md` depth 2. */
export interface StandaloneOldCopy {
  depth: number;
  name: string;
  path: string;
  /** Where its chain is; missing from an older backend, which kept every copy next to the file. */
  location?: StandaloneOldCopyLocation;
  /** The folder that holds it. */
  folder?: string;
  bytes: number;
  modifiedAt?: string | null;
  /** blake3 of its bytes; null above the edit limit (it can't be put back). */
  blake3?: string | null;
}

/** The latest soft save of an edit, kept in Code Hangar's data folder. The file itself is never touched. */
export interface StandaloneDraft {
  baseHash: string;
  text: string;
  savedAt: string;
  /** The file on disk now is exactly the text the draft started from. */
  fileMatches?: boolean;
  /**
   * Kept by an earlier Code Hangar under the drive letter and not moved yet.
   * With `fileMatches` false it may be another drive's draft, so it isn't
   * brought back on its own.
   */
  olderLayout?: boolean;
}

export type StandaloneVersionReason = "before_edit" | "before_put_back" | string;

/** A previous version an older Code Hangar kept in its own data folder. */
export interface StandaloneVersion {
  id: string;
  createdAt: string;
  bytes: number;
  blake3?: string;
  reason: StandaloneVersionReason;
}

export interface StandaloneInterruptedEntry {
  path: string;
  versionId?: string;
  startedAt?: string;
}

export interface StandaloneVersionsSummary {
  files: number;
  versions: number;
  bytes: number;
  interrupted: StandaloneInterruptedEntry[];
}
