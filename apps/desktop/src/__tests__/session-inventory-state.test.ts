// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { discoverySourceStatus, limitedPlacesNote } from "../discoveryPlacesNote";
import { sessionCountLabel, sessionInventoryReportState, sessionListHeadingHelp, sessionListMayMissAfter } from "../sessionInventoryState";
import { reviewInboxTitle } from "../views/OverviewView";
import type { ProjectDiscoveryReport } from "../types";

const appText = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

/** Runs the App effect whose code contains `marker`, as written, with these bindings. */
function appEffect(marker: string, bindings: Record<string, unknown>): void {
  const source = ts.createSourceFile("App.tsx", appText, ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
  let found: ts.Expression | undefined;
  const visit = (node: ts.Node) => {
    if (ts.isCallExpression(node) && node.expression.getText(source) === "useEffect"
      && node.arguments[0]?.getText(source).includes(marker)) found = node.arguments[0];
    ts.forEachChild(node, visit);
  };
  visit(source);
  if (!found) throw new Error(`Missing effect ${marker}`);
  const { outputText } = ts.transpileModule(`const selected = (${found.getText(source)});`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } });
  (new Function(...Object.keys(bindings), `${outputText}\nreturn selected;`)(...Object.values(bindings)) as () => void)();
}

describe("a conversation list kept on screen keeps its +", () => {
  it("takes a search's answer with the list it shows, and keeps it through every other state", () => {
    let listMayMiss = false;
    // The App's effect, run as the list's state changes to each of these in turn.
    const stateBecomes = (sessionInventoryState: string) => appEffect("sessionListMayMissAfter(sessionInventoryState, current)", {
      sessionInventoryState,
      setSessionListMayMiss: (update: (current: boolean) => boolean) => { listMayMiss = update(listMayMiss); },
      sessionListMayMissAfter
    });
    stateBecomes("partial");
    expect(listMayMiss).toBe(true);
    // Projects were added, or a new search failed: the list stays, and so does its "+".
    stateBecomes("cached");
    stateBecomes("unavailable");
    stateBecomes("cached");
    expect(listMayMiss).toBe(true);
    expect(sessionCountLabel(613, 613, false, "cached", listMayMiss)).toBe("613+");
    stateBecomes("fresh");
    expect(listMayMiss).toBe(false);
    // It runs each time the list's state changes, and only then.
    expect(appText).toContain("useEffect(() => {\n    setSessionListMayMiss((current) => sessionListMayMissAfter(sessionInventoryState, current));\n  }, [sessionInventoryState]);");
  });

  it("gives the list from last time its own answer at startup, and shows it", () => {
    expect(appText).toContain('setSessionInventoryState("cached");\n            // The list from last time keeps what that search said about it.\n            setSessionListMayMiss(sessionInventoryReportState(cachedReport) === "partial");');
    expect(appText).toContain("sessionCountLabel(displayedSessionGroups.count, sessionInventory.length, sessionListFiltersActive, sessionInventoryState, sessionListMayMiss)");
    expect(appText).toContain("data-help={sessionListHeadingHelp(sessionInventoryState, sessionListMayMiss)}");
  });
});

describe("limited session discovery", () => {
  const report: ProjectDiscoveryReport = {
    candidates: [], sessions: [], durationMs: 0, totalCandidates: 0, totalSessions: 0,
    searchedLocations: [{ sourceKind: "codex_sessions", sourceLabel: "Codex", path: "fixture://sessions", exists: true }]
  };
  it("accepts older reports and detects a limited source", () => {
    expect(sessionInventoryReportState(report)).toBe("fresh");
    expect(sessionInventoryReportState({ ...report, searchedLocations: [
      ...report.searchedLocations, { ...report.searchedLocations[0], scanLimited: true }
    ] })).toBe("partial");
  });
  it("counts a cut-off against the conversation list only when conversations may be missing", () => {
    const withPlace = (place: Partial<ProjectDiscoveryReport["searchedLocations"][number]>) => ({
      ...report,
      searchedLocations: [...report.searchedLocations, { ...report.searchedLocations[0], ...place }]
    });
    expect(sessionInventoryReportState(withPlace({ scanLimited: true, conversationsMayBeMissing: true }))).toBe("partial");
    // Every conversation was read; only project folders may be missing.
    expect(sessionInventoryReportState(withPlace({ scanLimited: true, conversationsMayBeMissing: false, ranOutOfTime: true }))).toBe("fresh");
    // A report made before the flag existed is read the safe way.
    expect(sessionInventoryReportState(withPlace({ scanLimited: true }))).toBe("partial");
    expect(sessionInventoryReportState(withPlace({ scanLimited: false, conversationsMayBeMissing: true }))).toBe("fresh");
  });
  it("says why a place wasn't read fully and what may be missing", () => {
    const place = report.searchedLocations[0];
    expect(discoverySourceStatus({ ...place, scanLimited: true, ranOutOfTime: true })).toBe("ran out of time");
    expect(discoverySourceStatus({ ...place, scanLimited: true, ranOutOfTime: false })).toBe("too big to read fully");
    expect(discoverySourceStatus({ ...place, scanLimited: true })).toBe("too big to read fully");
    expect(discoverySourceStatus(place)).toBe("found");
    expect(discoverySourceStatus({ ...place, exists: false })).toBe("not on this PC");
    const note = (...places: Partial<typeof place>[]) =>
      limitedPlacesNote({ ...report, searchedLocations: places.map((extra) => ({ ...place, scanLimited: true, ...extra })) });
    expect(limitedPlacesNote(report)).toBeNull();
    expect(note({})).toBe("1 place (Codex) was too big to read fully, so some projects or conversations may be missing from this list.");
    expect(note({ ranOutOfTime: true, conversationsMayBeMissing: true })).toBe(
      "Code Hangar ran out of time reading 1 place (Codex), so some projects or conversations may be missing from this list. Try again when your PC is less busy."
    );
    // Never "every conversation was read": a place whose conversations may be unread
    // is not flagged when they are agent chats the list leaves out.
    expect(note({ conversationsMayBeMissing: false }, { conversationsMayBeMissing: false })).toBe(
      "2 places (Codex) were too big to read fully, so this list may be missing some projects. No conversations are missing from it."
    );
    expect(note({ ranOutOfTime: true, conversationsMayBeMissing: false }, { conversationsMayBeMissing: true })).toBe(
      "2 places (Codex) couldn't be read fully, so some projects or conversations may be missing from this list."
    );
  });
  it("never shows a cut-off conversation count as complete", () => {
    expect(sessionCountLabel(790, 790, false, "fresh")).toBe("790");
    expect(sessionCountLabel(613, 613, false, "partial")).toBe("613+");
    expect(sessionCountLabel(12, 613, true, "partial")).toBe("12/613+");
    expect(sessionCountLabel(12, 790, true, "cached")).toBe("12/790");
    expect(sessionListHeadingHelp("partial")).toContain("there may be more conversations than this");
    expect(sessionListHeadingHelp("fresh")).not.toContain("+");
  });

  it("keeps the + on a list kept from a search that couldn't read everything", () => {
    // A list is shown as "cached" at startup (from the last search), after projects
    // are added and when a new search fails. It is still that search's list.
    expect(sessionCountLabel(613, 613, false, "cached", true)).toBe("613+");
    expect(sessionCountLabel(12, 613, true, "cached", true)).toBe("12/613+");
    expect(sessionCountLabel(790, 790, false, "cached", false)).toBe("790");
    expect(sessionListHeadingHelp("cached", true)).toContain("The + means Code Hangar couldn't read everything when it last looked");
    expect(sessionListHeadingHelp("cached", false)).not.toContain("The + means");
    // No list yet, or none: nothing to qualify.
    for (const state of ["restoring", "unavailable", "fresh"]) expect(sessionCountLabel(0, 0, false, state, true)).toBe("0");

    // A search's answer comes with its list; anything else keeps the list and its answer.
    expect(sessionListMayMissAfter("partial", false)).toBe(true);
    expect(sessionListMayMissAfter("fresh", true)).toBe(false);
    for (const next of ["cached", "restoring", "unavailable"]) {
      expect(sessionListMayMissAfter(next, true)).toBe(true);
      expect(sessionListMayMissAfter(next, false)).toBe(false);
    }
  });
  it("never reports an empty partial index as no newer records", () => {
    expect(reviewInboxTitle("partial", false, false, null, 0, 0)).toBe("Some conversations couldn’t be read. Here’s what was found.");
    expect(reviewInboxTitle("partial", false, false, null, 4, 0)).toContain("couldn’t be read");
    for (const count of [0, 4]) {
      expect(reviewInboxTitle("partial", false, false, null, count, 0)).not.toContain("No new AI work");
    }
    expect(reviewInboxTitle("partial", true, false, null, 0, 0)).toBe("Looking for AI conversations…");
  });
});
