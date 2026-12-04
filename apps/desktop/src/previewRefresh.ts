import type { FilePreview } from "./types";

export function privateFileHiddenReason(allowReveal: boolean) {
  return allowReveal
    ? "This file's contents are hidden to protect private data. Press Show contents to see it on this screen."
    : "This file's contents are hidden to protect private data. To see it, choose \"Let me show individual files\" in Settings › Protected files.";
}

/** Remove the body and all derived content before the replacement read starts. */
export function hideRevealedPreview(preview: FilePreview | null, allowReveal: boolean): FilePreview | null {
  if (!preview?.wasRevealed) return preview;
  return { ...preview, state: "blocked", wasRevealed: false, source: null, renderedHtml: null,
    headings: [], links: [], textEncoding: null, blockedReason: privateFileHiddenReason(allowReveal) };
}

/**
 * Refresh an unindexed path without ever sending a provisional project id to
 * the project-scoped preview command. Cold shell-open previews use the isolated
 * local-file reader until inventory attachment assigns a positive project id.
 */
export function refreshUnindexedPreview<T>(
  projectId: number,
  path: string,
  refreshLocal: (path: string) => Promise<T>,
  refreshAttached: (projectId: number, path: string) => Promise<T>
): Promise<T> {
  return projectId > 0
    ? refreshAttached(projectId, path)
    : refreshLocal(path);
}
