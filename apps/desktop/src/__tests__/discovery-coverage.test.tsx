import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { DiscoverProjectDiscoveryView } from "../views/DiscoverView";
import type { DiscoverySourceHit, ProjectDiscoveryReport } from "../types";

function renderCoverage(scanLimited?: boolean, flags: Pick<DiscoverySourceHit, "conversationsMayBeMissing" | "ranOutOfTime"> = {}) {
  const report: ProjectDiscoveryReport = {
    candidates: [], sessions: [], totalCandidates: 0, totalSessions: 0,
    durationMs: 12000,
    searchedLocations: [{
      sourceKind: "codex", sourceLabel: "Codex sessions",
      path: "C:\\Synthetic\\sessions", exists: true, scanLimited, ...flags
    }]
  };
  return renderToStaticMarkup(createElement(DiscoverProjectDiscoveryView, {
    loading: false, error: null, report,
    runProjectDiscovery: () => {}, addCandidateAsRoot: () => {},
    addVisibleCandidatesAsRoots: () => {}, onOpenSession: () => {}
  }));
}

describe("Discovery coverage disclosure", () => {
  it("discloses incomplete metadata even when zero candidates were returned", () => {
    const html = renderCoverage(true);
    expect(html).toContain('role="status"');
    expect(html).toContain("1 place (Codex sessions) was too big to read fully, so some projects or conversations may be missing from this list.");
    expect(html).toContain("An empty list doesn&#x27;t prove there are none.");
    // The place's own row, not the banner above: the banner never wraps the words in a bare span.
    expect(html).toContain("<span>too big to read fully</span>");
    expect(html).not.toContain("<span>found</span>");
    expect(html).toContain("Includes projects already in Code Hangar");
    expect(html).not.toContain(">All loaded<");
  });

  it("says a place ran out of time instead of calling it too big", () => {
    const html = renderCoverage(true, { ranOutOfTime: true, conversationsMayBeMissing: true });
    expect(html).toContain("<span>ran out of time</span>");
    expect(html).not.toContain("too big to read fully");
    expect(html).toContain("Code Hangar ran out of time reading 1 place (Codex sessions), so some projects or conversations may be missing from this list. Try again when your PC is less busy.");
  });

  it("keeps a separate note when only project folders may be missing", () => {
    const html = renderCoverage(true, { ranOutOfTime: false, conversationsMayBeMissing: false });
    expect(html).toContain("1 place (Codex sessions) was too big to read fully, so this list may be missing some projects. No conversations are missing from it.");
    expect(html).not.toContain("or conversations may be missing");
    // Not "every conversation was read": a store of agent chats this list leaves out
    // may be the place that was cut short.
    expect(html).not.toContain("Every conversation was read");
  });

  it.each([false, undefined])("does not invent a reading-limit failure for %s", (limited) => {
    const html = renderCoverage(limited);
    expect(html).not.toContain("too big to read fully");
    expect(html).not.toContain("may be missing from this list");
    // The place exists and was read in full, so its row says so.
    expect(html).toContain("<span>found</span>");
    expect(html).toContain("Includes projects already in Code Hangar");
  });
});
