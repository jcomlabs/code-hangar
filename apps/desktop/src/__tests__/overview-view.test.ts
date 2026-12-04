// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { OverviewView, buildReviewInboxItems, overviewFlowSafetyCopy, overviewInventoryHealth, overviewReadyProject, overviewRecapQueueSessions, overviewRecapStep, overviewSafeManageStep, overviewStaleBreakdown, overviewTweakStep, overviewUnderstandProjectStep, reviewInboxTitle } from "../views/OverviewView";
import { undatedSessionFingerprint } from "../reviewCheckpoint";
import { fileChangeCapabilityLabel } from "../capabilityPresentation";
import type { DashboardSummary, ProjectReviewCheckpoint, ProjectSummary, SessionDiscoveryCandidate, WatcherStatus } from "../types";

describe("overview recommended flow", () => {
  it("does not ask for the review marks before the app is ready", () => {
    // With no projects of your own the inventory is reported as "fresh" so the review inbox works.
    // It used to be reported that way from the first render, which made the Overview ask for the
    // review marks while the database was still opening: the call failed once and the first screen
    // after a start said "Couldn't load your review marks" until the person navigated away.
    // "restoring" is the state the inbox already renders as "Loading your AI conversations…", and
    // it keeps the request from being made until the app says it is ready.
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain('reviewInventoryState={!inventoryReady ? "restoring" : realProjectCount === 0 ? "fresh" : sessionInventoryState}');
    expect(app).not.toContain('reviewInventoryState={realProjectCount === 0 ? "fresh" : sessionInventoryState}');
    expect(reviewInboxTitle("restoring", false, false, null, 0, 0)).toBe("Loading your AI conversations…");
  });

  it("turns the first retrospective step into a project picker", () => {
    expect(overviewRecapStep(null)).toMatchObject({
      label: "Choose a project",
      detail: "Pick one in the sidebar to see its recent AI work."
    });
  });

  it("opens project docs only after a project is selected", () => {
    expect(overviewUnderstandProjectStep(null).enabled).toBe(false);
    expect(overviewUnderstandProjectStep(42)).toMatchObject({
      enabled: true,
      label: "Understand the code",
      detail: "Read its project docs, then the files that matter."
    });
    expect(overviewRecapStep(42)).toMatchObject({ label: "See what changed" });
    expect(overviewRecapStep(42).help).toContain("Nothing is run");
  });

  it("keeps the final journey step honest for mutable and read-only editions", () => {
    expect(overviewTweakStep(42, true)).toMatchObject({ enabled: true, label: "Make one safe change" });
    expect(overviewTweakStep(42, false)).toMatchObject({ enabled: true, label: "Read one file" });
    expect(overviewTweakStep(42, false).help).toContain("can’t change project files");
    expect(overviewTweakStep(null, true).enabled).toBe(false);
  });

  it("explains why Safe Manage is disabled when no project is selected", () => {
    expect(overviewSafeManageStep(null)).toMatchObject({
      enabled: false,
      detail: "Choose a project first to check it."
    });
  });

  it("keeps Safe Manage active once a project is selected", () => {
    expect(overviewSafeManageStep(42)).toMatchObject({
      enabled: true,
      label: "Review & clean",
      detail: "See what’s shared, private or used elsewhere."
    });
    expect(overviewSafeManageStep(42).help).toContain("Checking changes nothing");
  });

  it("describes the actual build capability in the recommended flow", () => {
    expect(overviewFlowSafetyCopy(false)).toContain("This version can’t change project files.");
    // Owner review (24 Nov 2026): one sentence; the promise is said once, in the card above.
    expect(overviewFlowSafetyCopy(true)).toBe("Start with a project’s files and recent AI work.");
    // Delete lives in Review & clean now (decision 13): the old "in Recovery" line is gone.
    expect(overviewFlowSafetyCopy(true)).not.toContain("Deleting permanently is a separate step, in Recovery.");
    expect(overviewFlowSafetyCopy(true)).not.toContain("read-only");
  });

  it("does not label a build read-only while the capability check is pending or has failed", () => {
    // The capability sentence comes from fileChangeCapabilityLabel; it names the check, never a verdict.
    expect(overviewFlowSafetyCopy(false, "checking")).toContain(fileChangeCapabilityLabel(false, "checking"));
    expect(overviewFlowSafetyCopy(false, "unavailable")).toContain(fileChangeCapabilityLabel(false, "unavailable"));
    expect(overviewFlowSafetyCopy(false, "checking")).toMatch(/checking whether/i);
    expect(overviewFlowSafetyCopy(false, "unavailable")).toMatch(/couldn.t check whether/i);
    for (const check of ["checking", "unavailable"] as const) {
      // While the capability is unknown, never claim what this version lacks.
      expect(overviewFlowSafetyCopy(false, check)).not.toContain("doesn't include file actions");
      expect(overviewFlowSafetyCopy(false, check)).not.toContain("can’t change project files");
      // Tied to the shared verdict itself, so a rewording of it cannot slip past this guard.
      expect(overviewFlowSafetyCopy(false, check)).not.toContain(fileChangeCapabilityLabel(false, "ready"));
    }
    expect(overviewFlowSafetyCopy(false, "ready")).toContain("can’t change project files");
  });

  it("keeps the recap queue to the three newest linked sessions", () => {
    const sessions = [1, 4, 2, 3].map((modifiedMs): SessionDiscoveryCandidate => ({
      path: `fixture://${modifiedMs}.jsonl`,
      displayName: `Session ${modifiedMs}`,
      sourceKind: "codex",
      sourceLabel: "Codex",
      sessionKind: "Codex session",
      confidence: "high",
      linkedProjectPaths: [],
      linkedRegisteredProjectIds: [42],
      association: "registered_project",
      modifiedMs
    }));

    expect(overviewRecapQueueSessions(sessions).map((session) => session.modifiedMs)).toEqual([4, 3, 2]);
  });

  it("builds a cross-project inbox from the saved review cutoffs", () => {
    const project = { id: 42, name: "Inbox project", path: "fixture://inbox", source: "fixture", contextCount: 1, pinned: false, scanState: "scanned" } satisfies ProjectSummary;
    const sessions = [100, 250, null].map((modifiedMs, index): SessionDiscoveryCandidate => ({
      path: `fixture://session-${index}.jsonl`,
      displayName: `Session ${index}`,
      sourceKind: "codex",
      sourceLabel: "Codex",
      sessionKind: "Codex session",
      confidence: "high",
      linkedProjectPaths: [project.path],
      linkedRegisteredProjectIds: [project.id],
      association: "registered_project",
      modifiedMs
    }));
    const checkpoint = { projectId: 42, reviewedAt: "2026-07-14T09:00:00Z", sessionCutoffMs: 200 } satisfies ProjectReviewCheckpoint;

    expect(buildReviewInboxItems([{ project, sessions }], [checkpoint])).toMatchObject([{
      project: { id: 42 },
      unreviewedCount: 1,
      unknownTimestampCount: 1,
      latestModifiedMs: 250,
      hasCheckpoint: true
    }]);
    expect(reviewInboxTitle("fresh", false, false, null, 1, 1)).toBe("1 new AI conversation since you last reviewed (1 has no date)");
    expect(reviewInboxTitle("cached", false, false, null, 1, 1)).toBe("1 new AI conversation since you last reviewed (1 has no date) · list may be out of date");
    expect(reviewInboxTitle("cached", false, false, null, 0, 0)).toBe("This conversation list may be out of date");
    expect(reviewInboxTitle("unavailable", false, false, null, 0, 0)).toBe("Your AI conversations aren’t available right now");
    expect(reviewInboxTitle("fresh", true, false, null, 1, 1)).toBe("Looking for AI conversations…");
    expect(reviewInboxTitle("cached", true, false, null, 1, 1)).toBe("Refreshing your saved conversation list…");
    expect(reviewInboxTitle("fresh", false, false, null, 0, 0)).toBe("No new AI work since you last reviewed");
    for (const title of [reviewInboxTitle("fresh", false, false, null, 2, 0), reviewInboxTitle("cached", false, false, null, 0, 0)]) {
      expect(title).not.toMatch(/session|index|record/i);
    }

    const acknowledged = {
      ...checkpoint,
      sessionCutoffMs: 300,
      undatedSessionFingerprint: undatedSessionFingerprint(sessions)
    };
    expect(buildReviewInboxItems([{ project, sessions }], [acknowledged])).toEqual([]);

    const withNewUndated = [...sessions, {
      ...sessions[2],
      path: "fixture://session-new-undated.jsonl",
      displayName: "New undated session"
    }];
    expect(buildReviewInboxItems([{ project, sessions: withNewUndated }], [acknowledged])).toMatchObject([{
      unreviewedCount: 0,
      unknownTimestampCount: 2
    }]);
  });
});

const dashboard: DashboardSummary = {
  totalProjects: 43,
  totalItems: 260728,
  contextFiles: 556,
  indexedDocuments: 480,
  nonIndexedItems: 224639,
  partialItems: 0,
  gitProjects: 18,
  sensitiveFiles: 937,
  protectedFiles: 963,
  scanRoots: 40,
  largestProjects: [],
  staleOrDirty: "current",
  adaptersNeedingReview: 0
};

const watcher: WatcherStatus = {
  generatedAtMs: 0,
  pollIntervalMs: 15000,
  debounceMs: 1000,
  staleProjects: 6,
  changedProjects: 0,
  projects: [],
  message: "6 known project root(s) need attention or a focused rescan."
};

describe("overview information density", () => {
  it("keeps technical Git and detector details collapsed on first render", () => {
    const html = renderToStaticMarkup(createElement(OverviewView, {
      showFlow: false,
      selectedProjectId: 42,
      realProjectCount: dashboard.totalProjects,
      mutationAvailable: false,
      dashboard,
      watcherStatus: watcher,
      dashboardLoading: false,
      gitStatus: null,
      adapters: [{
        id: 1,
        name: "generic_git_project",
        version: "1",
        adapterType: "builtin",
        source: "local",
        enabled: true,
        description: "Local Git detector"
      }],
      demosVisible: false,
      demoPreference: false,
      reduceMotion: true,
      formatBytes: (value: number) => `${value} B`,
      formatOptionalBytes: (value?: number | null) => `${value ?? 0} B`,
      onOpenProject: () => undefined,
      onAddProjects: () => undefined,
      onSetShowDemoProjects: () => undefined,
      onOpenScanFolders: () => undefined,
      onUnderstandProject: () => undefined,
      onOpenSafeManage: () => undefined,
      reviewProjectGroups: [],
      reviewInventoryState: "fresh",
      reviewInventoryRefreshing: false,
      reviewInventoryError: null,
      onRefreshReviewInventory: () => undefined,
      onOpenRecap: () => undefined,
      onOpenProjectRecap: () => undefined
    }));

    expect(html).toContain("Details");
    expect(html).toContain('aria-expanded="false"');
    expect(html).not.toContain("<h3>Git on this PC</h3>");
    expect(html).not.toContain("<h3>Built-in file recognisers</h3>");
    expect(html).not.toContain("Local Git Signals");
    expect(html).not.toContain("Local Detectors");
    // The status is one plain line; its counts stay behind Details.
    expect(html).toContain("6 project folders are out of date or missing");
    expect(html).not.toContain("Inventory health");
    expect(html).not.toContain("Stale roots");
    expect(html).not.toContain("Files and folders");
  });
});

describe("overview next steps", () => {
  const project = { id: 42, name: "Ready project", path: "C:\\Work\\Ready", source: "scan", contextCount: 1, pinned: false, scanState: "scanned" } satisfies ProjectSummary;
  const item = { project, unreviewedCount: 3, unknownTimestampCount: 0, latestModifiedMs: 5, hasCheckpoint: false };

  it("offers the most recently active project only before anything is picked or reviewed", () => {
    const ready = { realProjectCount: 2, selectedProjectId: null, inboxSettled: true, reviewedProjectCount: 0, inboxItems: [item] };
    expect(overviewReadyProject(ready)).toBe(project);
    expect(overviewReadyProject({ ...ready, selectedProjectId: 42 })).toBeNull();
    expect(overviewReadyProject({ ...ready, reviewedProjectCount: 1 })).toBeNull();
    expect(overviewReadyProject({ ...ready, inboxSettled: false })).toBeNull();
    expect(overviewReadyProject({ ...ready, realProjectCount: 0 })).toBeNull();
    expect(overviewReadyProject({ ...ready, inboxItems: [] })).toBeNull();
  });

  it("shows the ready card right after Open my projects, although the scan already selected a project", () => {
    const ready = { realProjectCount: 2, selectedProjectId: 42, firstScanJustFinished: true, inboxSettled: true, reviewedProjectCount: 0, inboxItems: [item] };
    expect(overviewReadyProject(ready)).toBe(project);
    // The one-shot signal never bypasses the other guards.
    expect(overviewReadyProject({ ...ready, reviewedProjectCount: 1 })).toBeNull();
    expect(overviewReadyProject({ ...ready, inboxSettled: false })).toBeNull();
    expect(overviewReadyProject({ ...ready, realProjectCount: 0 })).toBeNull();
    expect(overviewReadyProject({ ...ready, firstScanJustFinished: false })).toBeNull();
    // App sets the signal from the end card and clears it when the Overview is left.
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
    const endCard = app.slice(app.indexOf("          onOpenProjects={() => {"), app.indexOf("          onReviewSuggestions={() => {"));
    expect(endCard).toContain("setReadyCardPending(true);");
    expect(app).toContain("firstScanJustFinished={readyCardPending}");
    expect(app).toContain('if (primaryView !== "overview") setReadyCardPending(false);');
  });

  it("breaks the out-of-date count into its three causes instead of calling them all changed", () => {
    const projects = ["stale", "stale", "missing", "needs_scan", "clean"].map((state, index) => ({ scanRootId: index, name: `p${index}`, path: `C:\\p${index}`, state, reason: "" }));
    expect(overviewStaleBreakdown({ ...watcher, staleProjects: 4, projects })).toBe("2 changed since the last scan · 1 not found · 1 not scanned yet.");
    expect(overviewStaleBreakdown({ ...watcher, staleProjects: 0, projects })).toBeNull();
    expect(overviewStaleBreakdown(watcher)).toBeNull();
  });
});

describe("overview inventory health", () => {
  it("summarizes stale roots as the primary overview state", () => {
    const health = overviewInventoryHealth(dashboard, watcher);

    expect(health).toMatchObject({
      tone: "attention",
      title: "6 project folders are out of date or missing",
      progress: 85
    });
    expect(health.facts).toEqual([
      { label: "Up to date", value: 34 },
      { label: "Out of date or missing", value: 6 },
      { label: "Not fully scanned", value: 0 }
    ]);
  });

  it("surfaces partial scans when roots are otherwise fresh", () => {
    const health = overviewInventoryHealth({ ...dashboard, partialItems: 12 }, { ...watcher, staleProjects: 0 });

    expect(health).toMatchObject({
      tone: "attention",
      title: "12 folders weren’t fully scanned",
      progress: 82
    });
    expect(health.detail).toContain("at least what’s shown");
    expect(health.title).not.toContain("up to date");
    expect(health.facts.map((fact) => fact.label)).toEqual(["Project folders", "Out of date or missing", "Not fully scanned"]);
  });

  it("shows a ready state when the inventory has no reported scan attention", () => {
    const health = overviewInventoryHealth(dashboard, { ...watcher, staleProjects: 0 });

    expect(health).toMatchObject({
      tone: "ready",
      title: "Everything is up to date",
      progress: 100
    });
    expect(health.detail).toBe("All 40 project folders match their last scan and were fully scanned.");
    expect(health.facts).toEqual([
      { label: "Project folders", value: 40 },
      { label: "Out of date or missing", value: 0 },
      { label: "Not fully scanned", value: 0 }
    ]);
  });

  it("never calls the folders up to date before the first folder check has come back", () => {
    // App keeps watcherStatus null until its first poll (and while polling fails).
    const health = overviewInventoryHealth(dashboard, null);

    expect(health.tone).toBe("loading");
    expect(health.title).not.toMatch(/up to date/i);
    expect(health.detail).not.toContain("match their last scan and");
    expect(health.detail).toContain("can’t say whether");
    // An unknown count is left out, never shown as 0 or as "Up to date".
    expect(health.facts.map((fact) => fact.label)).not.toContain("Out of date or missing");
    expect(health.facts.map((fact) => fact.label)).not.toContain("Up to date");
  });

  it("still reports a scan that didn't finish while the folder check is pending", () => {
    const health = overviewInventoryHealth({ ...dashboard, partialItems: 3 }, null);

    expect(health.tone).toBe("attention");
    expect(health.title).toBe("3 folders weren’t fully scanned");
    expect(health.facts.map((fact) => fact.label)).toEqual(["Project folders", "Not fully scanned"]);
  });
});

describe("overview largest projects", () => {
  it("marks every size of a project that wasn't fully scanned with +", () => {
    const html = renderToStaticMarkup(createElement(OverviewView, {
      showFlow: false,
      selectedProjectId: null,
      realProjectCount: 2,
      mutationAvailable: false,
      dashboard: {
        ...dashboard,
        largestProjects: [
          { projectId: 1, name: "Partial project", path: "C:\\Work\\Partial", apparentBytes: 300, physicalBytes: 200, footprintPartial: true },
          { projectId: 2, name: "Full project", path: "C:\\Work\\Full", apparentBytes: 100, physicalBytes: 100, footprintPartial: false }
        ]
      },
      watcherStatus: { ...watcher, staleProjects: 0 },
      dashboardLoading: false,
      gitStatus: null,
      adapters: [],
      demosVisible: false,
      demoPreference: false,
      reduceMotion: true,
      formatBytes: (value: number) => `${value} B`,
      formatOptionalBytes: (value?: number | null) => `${value ?? 0} B`,
      onOpenProject: () => undefined,
      onAddProjects: () => undefined,
      onSetShowDemoProjects: () => undefined,
      onOpenScanFolders: () => undefined,
      onUnderstandProject: () => undefined,
      onOpenSafeManage: () => undefined,
      reviewProjectGroups: [],
      reviewInventoryState: "fresh",
      reviewInventoryRefreshing: false,
      reviewInventoryError: null,
      onRefreshReviewInventory: () => undefined,
      onOpenRecap: () => undefined,
      onOpenProjectRecap: () => undefined
    }));

    // Legend row and the chart's total both carry the + and its tooltip.
    expect(html).toContain("200 B+");
    expect(html).toContain("300 B+");
    expect(html).toContain("title=\"Not fully scanned. The real size may be larger.\"");
    expect(html).toContain("Partial project: at least 200 B");
    // A fully scanned project gets no +.
    expect(html).not.toContain("100 B+");
  });
});

describe("overview when counting fails", () => {
  it("says the count failed and offers Retry, instead of counting forever", () => {
    const failed = overviewInventoryHealth(null, null, true);
    expect(failed.title).toBe("Couldn’t count your files");
    expect(failed.title).not.toContain("Counting");
    expect(overviewInventoryHealth(null, null).title).toBe("Counting your files…");

    const props = {
      showFlow: false, selectedProjectId: null, realProjectCount: 0, mutationAvailable: false,
      dashboard: null, watcherStatus: null, dashboardLoading: false, gitStatus: null, adapters: [],
      demosVisible: false, demoPreference: false, reduceMotion: true,
      formatBytes: (value: number) => `${value} B`, formatOptionalBytes: (value?: number | null) => `${value ?? 0} B`,
      onOpenProject: () => undefined, onAddProjects: () => undefined, onSetShowDemoProjects: () => undefined,
      onOpenScanFolders: () => undefined, onUnderstandProject: () => undefined, onOpenSafeManage: () => undefined,
      reviewProjectGroups: [], reviewInventoryState: "fresh" as const, reviewInventoryRefreshing: false,
      reviewInventoryError: null, onRefreshReviewInventory: () => undefined, onOpenRecap: () => undefined,
      onOpenProjectRecap: () => undefined
    };
    const html = renderToStaticMarkup(createElement(OverviewView, { ...props, dashboardError: "Couldn’t refresh the overview.", onRetryDashboard: () => undefined }));
    expect(html).toContain("Couldn’t count your files");
    expect(html).toContain(">Retry</button>");
    // While a retry runs, it is counting again.
    const retrying = renderToStaticMarkup(createElement(OverviewView, { ...props, dashboardLoading: true, dashboardError: "x", onRetryDashboard: () => undefined }));
    expect(retrying).toContain("Counting your files…");
  });

  it("remembers the failed revision so neither auto-load effect retries it in a loop", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain("dashboardFailedRevisionRef.current = revision;");
    // Both auto-load effects stand down for exactly that revision.
    expect(app.split("if (dashboardFailedRevisionRef.current === footprintRevision) return;").length - 1).toBe(2);
    // Retry clears it; a new revision no longer matches it.
    expect(app).toMatch(/onRetryDashboard=\{\(\) => \{\s*dashboardFailedRevisionRef\.current = null;\s*void loadDashboardData\(\);/);
    expect(app).toContain("dashboardError={dashboardLoadError}");
  });
});
