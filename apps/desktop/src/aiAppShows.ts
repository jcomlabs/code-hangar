import type { AiAppShow } from "./types";

/**
 * An AI app's name as the window shows it: Code Hangar already sends it cleaned, capped and
 * tagged "(AI app)"; this keeps it so (no control or direction-changing characters, at most
 * 40 characters, always tagged), so an app calling itself "Code Hangar" can't pass for it.
 */
export function aiAppLabel(name: string | null | undefined): string {
  const tag = " (AI app)";
  const raw = (name ?? "").trim();
  const untagged = raw.endsWith(tag) ? raw.slice(0, -tag.length) : raw;
  const cleaned = Array.from(untagged)
    .map((char) => {
      const code = char.codePointAt(0) ?? 0;
      // Direction-changing and zero-width characters go; control characters become spaces.
      if (code === 0x061c || (code >= 0x200b && code <= 0x200f) || (code >= 0x202a && code <= 0x202e) || (code >= 0x2066 && code <= 0x206f) || code === 0xfeff) return "";
      if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) return " ";
      return char;
    })
    .join("")
    .replace(/\s+/g, " ")
    .trim();
  if (!cleaned) return "An AI app";
  const chars = Array.from(cleaned);
  const short = chars.length > 41 ? `${chars.slice(0, 40).join("").trim()}…` : cleaned;
  return `${short}${tag}`;
}

/** The note the window shows when an AI app showed the person something. */
export function aiAppShowNote(show: AiAppShow): string {
  const app = aiAppLabel(show.appName);
  const label = show.label?.trim();
  switch (show.kind) {
    case "project":
      return `${app} showed you the project ${label || "it chose"}.`;
    case "conversation":
      return `${app} showed you the conversation ${label || "it chose"}.`;
    case "file":
    case "loose_file":
      return `${app} showed you the file ${label || "it chose"}.`;
    case "old_copies":
      return `${app} showed you the old copies of ${label || "a file"}.`;
    case "recovery":
      return `${app} showed you Recovery.`;
    case "what_changed":
      return `${app} showed you What changed in ${label || "a project"}.`;
  }
}

/** Asks the Previous versions list of a file to unfold (show_old_copies). */
export const SHOW_PREVIOUS_VERSIONS_EVENT = "codehangar-show-previous-versions";
let previousVersionsWanted: number | null = null;

/** Unfold this file's Previous versions now if it is open, or as soon as it opens. */
export function requestShowPreviousVersions(nodeId: number) {
  previousVersionsWanted = nodeId;
  if (typeof window !== "undefined") window.dispatchEvent(new CustomEvent(SHOW_PREVIOUS_VERSIONS_EVENT, { detail: nodeId }));
}

/** Whether this file's list was asked to unfold (asked once: taken here). */
export function takeShowPreviousVersions(nodeId: number): boolean {
  if (previousVersionsWanted !== nodeId) return false;
  previousVersionsWanted = null;
  return true;
}
