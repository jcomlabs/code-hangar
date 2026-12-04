import type { ProjectStatusFilter } from "./projectVisibility";

/** The status filter in words, so Simple view (where the filter itself is
 * hidden) still says what the list is showing. */
const STATUS_FILTER_WORDS: Record<Exclude<ProjectStatusFilter, "all">, string> = {
  ready: "up to date",
  scanning: "being scanned",
  "needs-scan": "out of date or missing"
};

/** When the project list is compacted, distinguish matches from rows actually
 * shown. Kept independent of the deferred project reader for shell startup. */
export function projectSidebarSummaryLabel({
  matchCount,
  totalCount,
  collapsed,
  hiddenCount,
  statusFilter = "all"
}: {
  matchCount: number;
  totalCount: number;
  collapsed: boolean;
  hiddenCount: number;
  statusFilter?: ProjectStatusFilter;
}): string {
  const filterWords = statusFilter === "all" ? "" : ` · ${STATUS_FILTER_WORDS[statusFilter]}`;
  if (collapsed && hiddenCount > 0) {
    const shown = Math.max(0, matchCount - hiddenCount);
    return `Showing ${shown} of ${matchCount}${filterWords}`;
  }
  return `Showing ${matchCount} of ${totalCount}${filterWords}`;
}
