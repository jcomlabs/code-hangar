import type { FilePreview } from "../types";

/**
 * Project files: only UTF-8 text (with or without a byte order mark) can be
 * edited. A preview from an older backend carries no encoding and keeps
 * today's behaviour; the save path refuses anything that isn't UTF-8 either way.
 * (Viewer files can also edit UTF-16 and this PC's code page: viewerEncoding.ts.)
 */
export function textEncodingEditable(preview: Pick<FilePreview, "state"> & { textEncoding?: string | null } | null | undefined): boolean {
  if (!preview || preview.state !== "ready") return false;
  const encoding = preview.textEncoding;
  return encoding == null || encoding === "utf-8" || encoding === "utf-8-bom";
}

/** Project files: why editing is off for a file whose text isn't UTF-8, said before any typing. */
export function encodingEditReason(encoding: string | null | undefined): string | null {
  if (encoding == null || encoding === "utf-8" || encoding === "utf-8-bom") return null;
  if (encoding === "utf-16le" || encoding === "utf-16be") {
    return "This file is saved as UTF-16 text. Code Hangar can show it but can edit only UTF-8 text.";
  }
  return "This file isn't saved as UTF-8, so Code Hangar can show it but not edit it.";
}

/** `windows-1252`, `windows-1251`…: this PC's own (ANSI) code page. */
export function isCodePageEncoding(encoding: string | null | undefined): encoding is string {
  return typeof encoding === "string" && /^windows-\d+$/.test(encoding);
}

/** The reader's note above a file that isn't plain UTF-8. */
export function encodingReadingNotice(encoding: string | null | undefined): string | null {
  if (encoding === "utf-16le" || encoding === "utf-16be") return "This file is saved as UTF-16 text. It's shown as written.";
  if (encoding === "not-utf-8") return "This file isn't saved as UTF-8, so some characters show as �. Find and copy use what you see here. It can't be edited here.";
  if (!isCodePageEncoding(encoding)) return null;
  const number = encoding.slice(8);
  const label = number === "1252" ? "Western European (Windows-1252)" : `Windows-${number}`;
  return `This file isn't saved as UTF-8. Code Hangar shows it as ${label} text, this PC's own code page.`;
}
