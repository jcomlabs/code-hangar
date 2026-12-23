import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

/**
 * A project's Disk space page must show the size after the last scan, not the one
 * from before it.
 *
 * Two conditions matter. A finished scan has to refresh the footprint totals even
 * when neither the Overview nor the dashboard pane is on screen, because the
 * Re-scan button lives inside the project. And entering the space view has to
 * refresh a stale number, not only a missing one.
 *
 * Pinned on the source because the fix is a dependency and a condition, and the
 * vitest environment has no DOM to mount the app in.
 */
const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

describe("footprint totals follow the scan that changed them", () => {
  it("counts a finished scan as making the totals stale", () => {
    const refresh = app.slice(
      app.indexOf("const refreshAfterScanFinish = useCallback"),
      app.indexOf("const prepareDiscoverScope = useCallback")
    );
    expect(refresh, "a finished scan no longer marks the totals stale").toContain(
      "setFootprintRevision((current) => current + 1)"
    );
  });

  it("reloads the space view when its number predates the last scan", () => {
    const effect = app.slice(app.indexOf('projectView !== "space") return;'));
    const guard = effect.slice(0, effect.indexOf("loadDashboardData(true)"));
    expect(guard, "having any number must not count as having the current one").not.toContain(
      "if (selectedFootprint || dashboardLoading) return;"
    );
    expect(guard).toContain("dashboardFootprintRevisionRef.current === footprintRevision");
  });

  it("reloads the Overview too, which had the same guard", () => {
    // A scan finishing inside a project left the Overview's own totals behind:
    // its auto-load returned whenever a dashboard already existed, and the
    // scan-finish refresh only fired when the Overview was already on screen.
    // Between them, nothing could ever bring it up to date.
    const effect = app.slice(app.indexOf("const footprintStale = dashboardFootprintRevisionRef.current"));
    const guard = effect.slice(0, effect.indexOf("const timer = window.setTimeout"));
    expect(guard, "the Overview effect no longer measures staleness").toBeTruthy();
    expect(guard).toContain("adapters.length > 0 && !footprintStale");
    expect(guard).toContain("dashboardAutoLoadAttemptedRef.current && !footprintStale");
  });

  it("records which revision the loaded dashboard reflects", () => {
    const loader = app.slice(
      app.indexOf("const loadDashboardData = useCallback"),
      app.indexOf("const refreshSideData = useCallback")
    );
    // Captured before the await, so a scan finishing mid-flight leaves the
    // revision behind and the next entry reloads rather than trusting it.
    expect(loader.indexOf("const revision = footprintRevision")).toBeLessThan(
      loader.indexOf("await Promise.all")
    );
    expect(loader).toContain("dashboardFootprintRevisionRef.current = revision");
    expect(loader).toContain("footprintRevision]");
  });
});
