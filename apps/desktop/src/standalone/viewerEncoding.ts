// What the Viewer says about a file's encoding while editing. Viewer files can
// be edited as UTF-8, UTF-16 with a byte order mark, or this PC's own code
// page, and are saved back the same way (crates/hangar-db/src/text_decode.rs).
// Loaded with the Viewer screen only.
import { isCodePageEncoding } from "./textEncoding";

const CODE_PAGE_NAMES: Record<string, string> = {
  "874": "Thai",
  "932": "Japanese",
  "936": "Simplified Chinese",
  "949": "Korean",
  "950": "Traditional Chinese",
  "1250": "Central European",
  "1251": "Cyrillic",
  "1252": "Western European",
  "1253": "Greek",
  "1254": "Turkish",
  "1255": "Hebrew",
  "1256": "Arabic",
  "1257": "Baltic",
  "1258": "Vietnamese"
};

/** "Western European (Windows-1252)" for `windows-1252`; null for anything that isn't a code page. */
export function codePageLabel(encoding: string | null | undefined): string | null {
  if (!isCodePageEncoding(encoding)) return null;
  const number = encoding.slice("windows-".length);
  const name = CODE_PAGE_NAMES[number];
  return name ? `${name} (Windows-${number})` : `code page ${number}`;
}

/**
 * Viewer files: UTF-8, UTF-16 with a byte order mark and this PC's own code page
 * can be edited, and are saved back the same way. Only text Code Hangar can't
 * read exactly stays read-only (the backend says why for the rarer cases).
 */
export function viewerEncodingEditReason(encoding: string | null | undefined): string | null {
  if (encoding == null || encoding === "utf-8" || encoding === "utf-8-bom" || encoding === "utf-16le" || encoding === "utf-16be") return null;
  if (isCodePageEncoding(encoding)) return null;
  return "Code Hangar can't read this file's text exactly (it isn't UTF-8, UTF-16 or this PC's own code page), so it can show it but not edit it.";
}

/** Viewer: what the editor says about the file's encoding while editing, or null for plain UTF-8. */
export function viewerEncodingEditNote(encoding: string | null | undefined): string | null {
  if (encoding === "utf-16le" || encoding === "utf-16be") return "This file is saved as UTF-16 text. Saving keeps it that way.";
  const label = codePageLabel(encoding);
  return label ? `This file is saved as ${label} text, this PC's own code page. Saving keeps it that way, and Code Hangar tells you if you type a character it can't hold.` : null;
}
