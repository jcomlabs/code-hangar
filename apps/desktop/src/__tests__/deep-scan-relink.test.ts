import { describe, expect, it } from "vitest";

import { relinkDiscoveredSessions } from "../deepScanRelink";
import type { ProjectSummary, SessionDiscoveryCandidate } from "../types";

const session = (overrides: Partial<SessionDiscoveryCandidate> = {}): SessionDiscoveryCandidate => ({
  path: "C:\\sessions\\one.jsonl",
  displayName: "One",
  sourceKind: "claude",
  sourceLabel: "Claude",
  sessionKind: "conversation",
  confidence: "high",
  linkedProjectPaths: ["C:\\Work\\Project"],
  linkedRegisteredProjectIds: [],
  association: "unregistered_project_reference",
  ...overrides
});

const project = { id: 42, path: "c:/work/project/" } as ProjectSummary;

describe("Deep Scan session relinking", () => {
  it("reuses the refreshed project list without repeating discovery", () => {
    expect(relinkDiscoveredSessions([session()], [project])).toEqual([
      expect.objectContaining({ linkedRegisteredProjectIds: [42], association: "registered_project" })
    ]);
  });

  it("preserves existing ids, avoids duplicates and leaves unrelated sessions untouched", () => {
    const alreadyLinked = session({ linkedRegisteredProjectIds: [42], association: "registered_project" });
    const loose = session({ path: "C:\\sessions\\loose.jsonl", linkedProjectPaths: [], association: "loose_session" });
    const [linkedResult, looseResult] = relinkDiscoveredSessions([alreadyLinked, loose], [project]);

    expect(linkedResult.linkedRegisteredProjectIds).toEqual([42]);
    expect(looseResult).toBe(loose);
  });
});
