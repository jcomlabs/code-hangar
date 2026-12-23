import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";

import { clearFileLinksFilterRequest, ProjectFlowContext, requestFileLinksFilter } from "../projectFlow";
import { ProjectConnectionsHome, ProjectSpaceHome, graphFiltersForCounts, resolveMapFilter } from "../views/ProjectHomeViews";
import { orphanReferenceSummary } from "../ui";
import type { GraphMap, ProjectSummary } from "../types";

/**
 * Each project tab ends with the step that naturally comes next instead of a
 * dead end: Disk space leads to the biggest items and to the cleanup check, the
 * Details pane's Review & clean starts the (read-only) check like the file menu
 * does, and the conversation reader leads to What changed for that conversation.
 */
const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
// The open conversation and its Details pane, loaded when a conversation opens.
const sessionView = readFileSync(new URL("../views/SessionCenterView.tsx", import.meta.url), "utf8") as string;
const inspector = readFileSync(new URL("../views/InspectorView.tsx", import.meta.url), "utf8") as string;
const homeViews = readFileSync(new URL("../views/ProjectHomeViews.tsx", import.meta.url), "utf8") as string;
const overview = readFileSync(new URL("../views/OverviewView.tsx", import.meta.url), "utf8") as string;

const project: ProjectSummary = { id: 7, name: "Sample", path: "C:\\Work\\Sample", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" };
const footprint = { projectId: 7, name: "Sample", path: project.path, apparentBytes: 4096, physicalBytes: 8192, footprintPartial: true };

function spaceHome() {
  return createElement(ProjectSpaceHome, {
    project,
    footprint,
    scanState: "scanned",
    scanAction: null,
    formatOptionalBytes: (value?: number | null) => `${value ?? 0} B`,
    projectStateLabel: () => "Scanned"
  });
}

describe("Disk space next steps", () => {
  it("ends with See biggest items and Check what could be cleaned when the workspace provides them", () => {
    const html = renderToStaticMarkup(createElement(
      ProjectFlowContext.Provider,
      { value: { openProjectView: vi.fn(), startProjectCleanupCheck: vi.fn() } },
      spaceHome()
    ));
    expect(html).toContain("See biggest items");
    expect(html).toContain("Check what could be cleaned");
    expect(html).toContain("Checking changes nothing");
    // Measures keep their glossary names and never read as a safety verdict.
    expect(html).toContain("Space on disk");
    expect(html).toContain("Total file size");
    expect(html).toContain("They don’t say what’s safe to delete.");
    expect(html).not.toContain("Disk space used on disk");
    // A scan that didn't finish shows "+" and never "Up to date".
    expect(html).toContain("8192 B+");
    expect(html).toContain("Not fully scanned");
    expect(html).not.toContain("Up to date");
    expect(html).toContain("Scan stopped early");
    // The facts are named, not left as sentence fragments.
    expect(html).toContain("<small>Folder</small>");
    expect(html).toContain("<small>Sizes</small>");
    expect(html).not.toContain("These numbers are<");
    // Space on disk above the total file size says by how much, never a capped "100%".
    expect(html).toContain("100% more than the total file size. Small files each take at least one block on the drive.");
    expect(html).toContain('style="width:100%"');
  });

  it("leaves out the Sizes fact when it would repeat the Folder fact", () => {
    const html = renderToStaticMarkup(createElement(ProjectSpaceHome, {
      project,
      footprint: { ...footprint, physicalBytes: 2048, footprintPartial: false },
      scanState: "scanned",
      scanAction: null,
      formatOptionalBytes: (value?: number | null) => `${value ?? 0} B`,
      projectStateLabel: () => "Up to date"
    }));
    expect(html).toContain("<small>Folder</small>");
    expect(html).not.toContain("<small>Sizes</small>");
    expect(html).toContain("50% of the total file size");
  });

  it("leaves the buttons out when nothing can act on them", () => {
    const html = renderToStaticMarkup(spaceHome());
    expect(html).not.toContain("See biggest items");
    expect(html).not.toContain("Check what could be cleaned");
  });
});

describe("File links opened from Disk space", () => {
  const map: GraphMap = {
    projectId: 7,
    nodes: [{
      nodeId: 11,
      projectId: 7,
      path: "models/big.safetensors",
      displayName: "big.safetensors",
      itemKind: "file",
      graphKind: "model:checkpoint",
      confidence: "high",
      details: [],
      physicalBytes: 1024,
      protectedOrSensitive: false,
      sharedProjectIds: []
    }],
    edges: [],
    issues: [],
    totalNodes: 2,
    totalEdges: 0,
    totalIssues: 0,
    partial: false
  };
  const render = () => renderToStaticMarkup(createElement(ProjectConnectionsHome, {
    preview: null,
    relationships: null,
    relationshipsMembership: null,
    relationshipsLoading: false,
    graphMap: map,
    graphMapLoading: false,
    graphMapError: null,
    graphMapExpansion: { status: "idle", loadedItems: 1, totalItems: 1, message: null },
    onExpandGraphMap: vi.fn(),
    onPauseGraphMap: vi.fn(),
    onContinueGraphMap: vi.fn(),
    onOpen: vi.fn(),
    onContextMenu: vi.fn()
  }));

  it("keeps the requested filter while the map reloads, and decides only on the loaded map", () => {
    const emptyCounts = { mapped: 0, workflows: 0, cachedWorkflows: 0, models: 0, cachedModels: 0, caches: 0, modelUses: 0, unreferenced: 0, risk: 0, issues: 0, cacheIssues: 0 };
    const loadedCounts = { ...emptyCounts, mapped: 3, models: 2, caches: 1 };
    // App clears the map and reloads it when File links opens: every count is 0 meanwhile.
    expect(graphFiltersForCounts(emptyCounts)).toEqual(["all"]);
    expect(resolveMapFilter("assets", graphFiltersForCounts(emptyCounts), false)).toBe("assets");
    expect(resolveMapFilter("assets", graphFiltersForCounts(loadedCounts), true)).toBe("assets");
    // Only a loaded map without that category falls back to All items.
    expect(resolveMapFilter("assets", graphFiltersForCounts(emptyCounts), true)).toBe("all");
    // The tab waits for its own load, not for the map left over from an earlier visit.
    expect(homeViews).toContain("const waitingForFreshMap = useRef(requestedFilter !== null);");
    expect(homeViews).toContain("if (graphMapLoading || !graphMap) waitingForFreshMap.current = false;");
    expect(homeViews).toContain("const next = resolveMapFilter(mapFilter, mapFilters, mapReady);");
    expect(homeViews).not.toContain("if (!mapFilters.includes(mapFilter)) setMapFilter(\"all\");");
  });

  it("names the project-wide list for what it holds: not every item is a broken link", () => {
    const withCandidates: GraphMap = {
      ...map,
      issues: [
        { nodeId: 11, projectId: 7, kind: "duplicate_model_candidate", confidence: "Medium", target: "model candidates" },
        { nodeId: 11, projectId: 7, kind: "unresolved_markdown_link", confidence: "Medium", target: "docs/lost.md" }
      ]
    };
    const html = renderToStaticMarkup(createElement(ProjectConnectionsHome, {
      preview: null,
      relationships: null,
      relationshipsMembership: null,
      relationshipsLoading: false,
      graphMap: withCandidates,
      graphMapLoading: false,
      graphMapError: null,
      graphMapExpansion: { status: "idle", loadedItems: 1, totalItems: 1, message: null },
      onExpandGraphMap: vi.fn(),
      onPauseGraphMap: vi.fn(),
      onContinueGraphMap: vi.fn(),
      onOpen: vi.fn(),
      onContextMenu: vi.fn()
    }));
    expect(html).toContain("<h3>Links and files to check</h3>");
    expect(html).toContain("things to check");
    expect(html).not.toContain("broken or unclear links</span>");
    // Each row still says exactly what it is.
    expect(html).toContain("Possible duplicate model");
    expect(html).toContain("Link points at a file that is not there");
  });

  it("opens on Biggest items when asked, and on All items otherwise", () => {
    requestFileLinksFilter("assets");
    expect(render()).toMatch(/aria-selected="true"[^>]*>Biggest items</);
    clearFileLinksFilterRequest();
    expect(render()).toMatch(/aria-selected="true"[^>]*>All items</);
  });

  it("puts the open-a-file hint at the top and calls the page File links", () => {
    const html = render();
    expect(html.indexOf("Open a file (from Files, or from the lists below)")).toBeGreaterThanOrEqual(0);
    expect(html.indexOf("Open a file (from Files, or from the lists below)")).toBeLessThan(html.indexOf("All items"));
    expect(html).toContain("How this project’s files link together");
    expect(html).not.toContain("Hangar Map");
    expect(html).not.toContain("Gate 2");
  });
});

describe("chained entry points in App", () => {
  it("starts the read-only cleanup check from the Details pane, like the file menu", () => {
    expect(inspector).toContain("if (startCleanupCheck) startCleanupCheck(preview.nodeId);");
    expect(app).toContain("startCleanupCheck={(nodeId) => void buildPreviewPlan(nodeId)}");
    expect(inspector).not.toContain("Press Load review when ready");
  });

  it("gives Viewer no way into Review & clean or to other projects, like the file menus", () => {
    const flow = app.slice(app.indexOf("const projectFlowActions = useMemo"), app.indexOf("// Investigate an arbitrary folder by path"));
    expect(flow).toContain("if (shellViewer) return { openProjectView: showProjectWorkspace };");
    expect(flow).toContain("shellViewer, showProjectWorkspace, showReview]);");
    // The Details pane hides its Review & clean button in Viewer.
    expect(app).toContain("reviewAvailable={!shellViewer}");
    expect(inspector).toContain("{reviewAvailable ? (");
  });

  it("feeds What changed the conversation-list state it needs before saying all caught up", () => {
    const flow = app.slice(app.indexOf("const projectFlowActions = useMemo"), app.indexOf("// Investigate an arbitrary folder by path"));
    expect(flow).toContain("reviewListComplete: (realProjectCount === 0 || sessionInventoryState === \"fresh\")");
    expect(flow).toContain("&& !sessionInventoryRefreshing");
    expect(flow).toContain("&& !sessionInventoryError");
  });

  it("keeps an existing whole-project check (and its backup) when Disk space asks for one", () => {
    const flow = app.slice(app.indexOf("const projectFlowActions = useMemo"), app.indexOf("// Investigate an arbitrary folder by path"));
    expect(flow).toContain("const alreadyChecked = planTargetNode === null");
    expect(flow).toContain("if (!alreadyChecked) void buildPreviewPlan(selectedProject.id);");
    expect(app).toContain("<ProjectFlowContext.Provider value={projectFlowActions}>");
  });

  it("leads from a conversation to What changed with that conversation selected", () => {
    expect(sessionView).toContain("See what this conversation changed");
    expect(app).toContain("requestRecapConversation(previewSessionProject.id, recapConversationKey(previewSession));");
    expect(app).toContain("openProjectRecap(previewSessionProject.id);");
  });

  it("opens a project from the size chart on its Disk space tab", () => {
    expect(app).toContain("onOpenProjectSpace={(projectId) => {");
    expect(app).toContain("showProjectWorkspace(\"space\");");
  });

  it("titles the conversation details for a conversation and shows sizes in plain words", () => {
    expect(sessionView).toContain("label=\"Conversation details\"");
    expect(sessionView).toContain("Showing the {sessionPartShown(preview.path)} {formatBytes(preview.previewLimitBytes)} of {formatBytes(preview.sizeBytes)}");
    expect(sessionView).toContain("Load everything");
    for (const source of [app, sessionView]) {
      expect(source).not.toContain("window loaded");
      expect(source).not.toContain("written to SQLite");
    }
  });
});

describe("Git on this PC", () => {
  it("states the real limit: Code Hangar runs Git only to read, and never contacts a server", () => {
    // What changed runs read-only Git commands (hangar-api project_review.rs run_git).
    expect(overview).toContain("Code Hangar only runs Git commands that read, and never contacts a Git server.");
    expect(overview).not.toContain("never runs Git");
    expect(overview).not.toContain("doesn’t run Git commands");
  });
});

describe("Details pane link wording", () => {
  it("shows the ui.tsx summary as it is, and the summary names the real button", () => {
    // ui.tsx already speaks the File links words, so the pane keeps no mapping.
    expect(orphanReferenceSummary(true, null).reason).toBe("Press Check what links here to find out.");
    expect(inspector).toContain("Check what links here");
    expect(inspector).not.toContain("plainReferenceText");
    expect(inspector).not.toContain("PLAIN_REFERENCE_TEXT");
    for (const field of ["state", "confidenceLabel", "countLabel", "reason"]) {
      expect(inspector).toContain(`{referenceSummary.${field}}`);
    }
  });

  it("answers which files link here in one card that says the count and lists the files", async () => {
    const { InspectorView } = await import("../views/InspectorView");
    const preview = {
      nodeId: 11, projectId: 7, path: "C:\\Work\\Sample\\docs\\guide.md", displayPath: "docs/guide.md", displayName: "guide.md",
      mode: "rendered", state: "ready", fileKind: "markdown", sizeBytes: 120, truncated: false, previewLimitBytes: 1024,
      wasRevealed: false, headings: [], links: []
    } as never;
    const link = (nodeId: number, displayName: string) => ({ nodeId, projectId: 7, path: `docs/${displayName}`, displayName, itemKind: "file", kind: "markdown_link", confidence: "high" });
    const relationships = { nodeId: 11, projectId: 7, outgoing: [], incoming: [link(12, "README.md"), link(13, "index.md")], issues: [] };
    const noop = () => undefined;
    const render = (previewOrphanStatus: unknown) => renderToStaticMarkup(createElement(InspectorView, {
      preview, folderExplanation: null, gitStatus: null, relationships, relationshipsLoading: false,
      previewOrphanStatus: previewOrphanStatus as never, advancedMode: false, selectedProject: project, mutationAvailable: false,
      mutationLockLoading: false, mutationLockInspection: null, duplicateLoading: false, fileOrphanLoading: false,
      inspectCurrentFileDuplicates: noop, evaluateCurrentFileOrphan: noop, inspectCurrentFileLock: noop,
      setPlanTargetNode: noop, setOperationPlan: noop, setRiskReport: noop, showReview: noop, setStatusText: noop, openNode: noop
    }));

    // Before the check: the files already loaded carry the card, never "Not checked yet" above a list.
    const listed = render(null);
    expect(listed.split("Files that link here</span>")).toHaveLength(2);
    expect(listed).toContain("2 links point here");
    expect(listed).toContain("README.md");
    expect(listed).toContain("index.md");
    expect(listed).not.toContain("Not checked yet");
    expect(listed).toContain("Check what links here</button>");
    // The old pair of cards, and the second copy of the list under File links, are gone.
    for (const retired of ["Links to this file", "Files linking here", "<h4>Files that link here</h4>"]) {
      expect(listed).not.toContain(retired);
    }

    // After the check: the summary from ui.tsx, with the count, above the same list.
    const checked = render({ nodeId: 11, projectId: 7, evaluated: true, isCandidate: false, incomingReferences: 3, protectedOrSensitive: false, footprintPartial: false });
    expect(checked).toContain("Links found");
    expect(checked).toContain("Links pointing here: 3");
    expect(checked).toContain("README.md");

    // A file nothing links to still says so as a hint, not a delete list.
    const none = renderToStaticMarkup(createElement(InspectorView, {
      preview, folderExplanation: null, gitStatus: null, relationships: { ...relationships, incoming: [] }, relationshipsLoading: false,
      previewOrphanStatus: null, advancedMode: false, selectedProject: project, mutationAvailable: false,
      mutationLockLoading: false, mutationLockInspection: null, duplicateLoading: false, fileOrphanLoading: false,
      inspectCurrentFileDuplicates: noop, evaluateCurrentFileOrphan: noop, inspectCurrentFileLock: noop,
      setPlanTargetNode: noop, setOperationPlan: noop, setRiskReport: noop, showReview: noop, setStatusText: noop, openNode: noop
    }));
    expect(none).toContain("Not checked yet");
    expect(none).toContain("Finding no links doesn’t mean the file is safe to delete.");
  });
});
