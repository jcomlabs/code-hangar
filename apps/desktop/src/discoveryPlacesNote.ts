// What Find projects says about the places it checked. Only that lazy view
// uses these, so they live apart from sessionInventoryState.ts (which the app
// shell loads at start).
import { sourceMayMissConversations } from "./sessionInventoryState";
import type { DiscoverySourceHit, ProjectDiscoveryReport } from "./types";

/** A place's status in Find projects › Places checked. */
export function discoverySourceStatus(source: DiscoverySourceHit): string {
  if (source.scanLimited === true) return source.ranOutOfTime === true ? "ran out of time" : "too big to read fully";
  return source.exists ? "found" : "not on this PC";
}

/**
 * Find projects' note when some places couldn't be read to the end, naming why and
 * whether conversations or only projects may be missing. Null when every place was read.
 */
export function limitedPlacesNote(report: ProjectDiscoveryReport | null | undefined): string | null {
  const limited = report?.searchedLocations.filter((source) => source.scanLimited === true) ?? [];
  if (limited.length === 0) return null;
  // Named, so a search of one small folder doesn't read as if that folder was too slow:
  // the places cut short are usually AI apps' records elsewhere on this PC (24 Nov).
  const names = [...new Set(limited.map((source) => source.sourceLabel).filter(Boolean))];
  const named = names.length > 0 ? ` (${names.slice(0, 3).join(", ")}${names.length > 3 ? "…" : ""})` : "";
  const places = `${limited.length} place${limited.length === 1 ? "" : "s"}${named}`;
  // Not "every conversation was read": a store of agent chats this list leaves out
  // may have been cut short too. None of the conversations the list shows is missing.
  const missing = limited.some(sourceMayMissConversations)
    ? "some projects or conversations may be missing from this list."
    : "this list may be missing some projects. No conversations are missing from it.";
  if (limited.every((source) => source.ranOutOfTime !== true)) {
    return `${places} ${limited.length === 1 ? "was" : "were"} too big to read fully, so ${missing}`;
  }
  if (limited.every((source) => source.ranOutOfTime === true)) {
    return `Code Hangar ran out of time reading ${places}, so ${missing} Try again when your PC is less busy.`;
  }
  return `${places} couldn't be read fully, so ${missing}`;
}
