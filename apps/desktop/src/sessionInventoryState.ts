import type { DiscoverySourceHit, ProjectDiscoveryReport } from "./types";

/**
 * Whether a place that couldn't be read to the end may have left out a conversation
 * the list would show. A cut-off where only project folders may be missing doesn't
 * count, nor one among agent chats the list leaves out (the report doesn't flag
 * those). A report made before that flag existed is read the safe way: any cut-off
 * counts.
 */
export function sourceMayMissConversations(source: DiscoverySourceHit): boolean {
  return source.scanLimited === true && source.conversationsMayBeMissing !== false;
}

export function sessionInventoryReportState(report: ProjectDiscoveryReport): "fresh" | "partial" {
  return report.searchedLocations.some(sourceMayMissConversations) ? "partial" : "fresh";
}

/**
 * Whether the conversation list on screen may be missing some, once the list's
 * state changes to `next`. A search's own answer ("fresh" or "partial") comes with
 * the list it puts on screen. Any other change keeps that list, and its answer with
 * it: a list kept as "cached" (after projects are added, or when a new search fails)
 * keeps its "+".
 */
export function sessionListMayMissAfter(next: string, current: boolean): boolean {
  if (next === "partial") return true;
  if (next === "fresh") return false;
  return current;
}

function sessionListIsAtLeast(inventoryState: string, listMayMiss: boolean): boolean {
  return inventoryState === "partial" || (inventoryState === "cached" && listMayMiss);
}

/**
 * The sidebar's AI conversations count. While a place couldn't be read to the end
 * ("partial", or a "cached" list from such a search), the count is "at least"
 * ("790+"), like any result from a scan that didn't finish (the interface wording contract),
 * so a list cut short never looks complete.
 */
export function sessionCountLabel(shown: number, total: number, filtersActive: boolean, inventoryState: string, listMayMiss = false): string {
  const atLeast = sessionListIsAtLeast(inventoryState, listMayMiss) ? "+" : "";
  return filtersActive ? `${shown}/${total}${atLeast}` : `${shown}${atLeast}`;
}

const SESSION_LIST_HELP = "Conversations your AI apps saved on this PC (ChatGPT, Claude, Cursor, Antigravity, OpenCode, Oh My Pi and Hermes), grouped by project. Show or hide them here.";

/** The sidebar heading's help, saying what the "+" means while the list is incomplete. */
export function sessionListHeadingHelp(inventoryState: string, listMayMiss = false): string {
  return sessionListIsAtLeast(inventoryState, listMayMiss)
    ? `${SESSION_LIST_HELP} The + means Code Hangar couldn't read everything when it last looked, so there may be more conversations than this. Press refresh to try again.`
    : SESSION_LIST_HELP;
}
