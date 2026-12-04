import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { isMarkedLocation, locationHelp, locationPillLabel, markedOrNull, refreshSummary } from "../projectLocation";
import type { ProjectLocation } from "../types";

const at = (status: ProjectLocation["status"], extra: Partial<ProjectLocation> = {}): ProjectLocation => ({
  projectId: 1,
  path: "C:\\Work\\proj",
  status,
  newPath: null,
  ...extra
});

/**
 * Refresh (owner decisions, 20 Nov 2026): a project moved on the same drive is
 * followed; one that can't be found, or whose drive isn't connected, stays listed
 * and marked. Nothing is removed on its own.
 */
describe("Refresh marks, never removes", () => {
  it("marks only projects that can't be found or whose drive is off", () => {
    expect(isMarkedLocation(at("missing"))).toBe(true);
    expect(isMarkedLocation(at("driveOff"))).toBe(true);
    for (const status of ["here", "moved", "unknown"] as const) {
      expect(isMarkedLocation(at(status))).toBe(false);
      expect(markedOrNull(at(status))).toBeNull();
    }
    expect(locationPillLabel("missing")).toBe("Not found");
    expect(locationPillLabel("driveOff")).toBe("Drive not connected");
  });

  it("says what happened, and that nothing was removed", () => {
    expect(refreshSummary([], [], 0)).toBe("Every project is where Code Hangar expects it. Now looking for new projects…");
    const line = refreshSummary([at("moved", { newPath: "C:\\New\\proj" })], [at("missing"), at("driveOff")], 0);
    expect(line).toContain("Followed 1 moved project to C:\\New\\proj");
    expect(line).toContain("1 project not found");
    expect(line).toContain("1 on a drive that isn't connected");
    expect(line).toContain("Nothing was removed.");
    const drive = markedOrNull(at("driveOff", { path: "E:\\Backup\\proj" }));
    expect(drive && locationHelp(drive)).toContain("E: isn't connected");
  });

  it("offers Check again and Locate… on a marked project, and a Refresh button", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain('label: "Check again"');
    expect(app).toContain('label: "Locate…"');
    expect(app).toContain('aria-label="Refresh projects"');
    // Moves are followed before Find all runs, so a moved project is never added twice.
    expect(app.indexOf("api.projectsLocationCheck()")).toBeLessThan(app.indexOf("void runGlobalDeepScan();\n  }, [followMovedProject"));
  });
});
