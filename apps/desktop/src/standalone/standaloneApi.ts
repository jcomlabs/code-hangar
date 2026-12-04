import { open } from "@tauri-apps/plugin-dialog";

import { hasTauriRuntime, optionalCommand } from "../api";
import type { PreviewMode } from "../types";
import type { StandaloneEditCommands } from "./standaloneEditApi";
import type {
  StandaloneDocument,
  StandaloneFolderListing,
  StandaloneLinkTarget,
  StandaloneProjectSuggestion
} from "./standaloneTypes";

export const VIEWER_UNAVAILABLE = "Viewer works only in the Code Hangar app, not in this browser preview. Nothing was opened.";
export const VIEWER_READ_ONLY_EDITION = "This version of Code Hangar only reads files.";

/** The backend preview modes: Edit text reads Source. */
export function viewerBackendMode(mode: PreviewMode): "rendered" | "source" {
  return mode === "rendered" ? "rendered" : "source";
}

export function viewerCommand<T>(command: string, args: Record<string, unknown> | undefined, missing: string): Promise<T> {
  if (!hasTauriRuntime()) return Promise.reject(new Error(VIEWER_UNAVAILABLE));
  return optionalCommand<T>(command, args, async () => { throw new Error(missing); });
}

const READ_MISSING = "This version of Code Hangar can't open files outside your projects. Nothing was opened.";

/**
 * The Viewer's reading commands. None of them adds anything to Code Hangar's
 * list. The editing commands load with the Viewer screen itself
 * (`standaloneEditApi.ts`), so they cost the first screen nothing.
 */
export const standaloneApi = {
  open: (path: string, mode: PreviewMode, firstFrame = false) =>
    viewerCommand<StandaloneDocument>("standalone_open", { path, mode: viewerBackendMode(mode), firstFrame }, READ_MISSING),
  listFolder: (root: string, relativePath?: string | null) =>
    viewerCommand<StandaloneFolderListing>("standalone_list_folder", { root, relativePath: relativePath || null }, READ_MISSING),
  resolveLink: (root: string, fromPath: string, target: string) =>
    viewerCommand<StandaloneLinkTarget>("standalone_resolve_link", { root, fromPath, target }, READ_MISSING),
  projectSuggestion: (path: string) =>
    viewerCommand<StandaloneProjectSuggestion>("standalone_project_suggestion", { path }, READ_MISSING),
  /** A read-only file picker; choosing a file reads it and adds nothing. */
  async pickFile(title = "Open a file in Viewer"): Promise<string | null> {
    if (!hasTauriRuntime()) return null;
    const result = await open({
      directory: false,
      multiple: false,
      title,
      filters: [
        { name: "Markdown", extensions: ["md", "markdown", "mdx", "mdc"] },
        { name: "Text", extensions: ["txt"] },
        { name: "All files", extensions: ["*"] }
      ]
    });
    return typeof result === "string" ? result : null;
  },
  async pickFolder(title = "Open a folder in Viewer"): Promise<string | null> {
    if (!hasTauriRuntime()) return null;
    const result = await open({ directory: true, multiple: false, title });
    return typeof result === "string" ? result : null;
  }
};

/** The reading commands alone (what the Viewer's session needs). */
export type StandaloneReadApi = typeof standaloneApi;

/** Every Viewer command, reading and editing. */
export type StandaloneApi = StandaloneReadApi & StandaloneEditCommands;

export function viewerErrorText(error: unknown): string {
  const text = error instanceof Error ? error.message : String(error);
  return text.trim() || "Something went wrong. Nothing was changed.";
}
