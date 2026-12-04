// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import { selectedProjectActivation, type ProjectLoadStatus } from "../useProjectWorkspace";
import { INITIAL_WORKSPACE_ROUTE, sameWorkspaceRoute, shouldRecordWorkspaceRoute, statusWithSidebarNote, workspaceRouteStatusText, type WorkspaceRoute } from "../workspaceRoute";
import type { LearningDestination } from "../views/LearningCenter";
import type { SessionDiscoveryCandidate } from "../types";
import type { DiscoveryConversationList } from "../views/DiscoverView";

const app = ts.createSourceFile("App.tsx", readFileSync(new URL("../App.tsx", import.meta.url), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);

// Run the production callbacks together, including their real history helpers.
// Each render captures a route snapshot; setters do not mutate that closure.
// This preserves React's same-event batching semantics responsible for the bug.
function callback(name: string, bindings: Record<string, unknown>): unknown {
  let body: ts.Expression | undefined;
  const visit = (node: ts.Node) => {
    if (ts.isVariableDeclaration(node) && node.name.getText(app) === name
      && node.initializer && ts.isCallExpression(node.initializer)
      && node.initializer.expression.getText(app) === "useCallback") body = node.initializer.arguments[0];
    ts.forEachChild(node, visit);
  };
  visit(app);
  if (!body) throw new Error(`Actual App callback not found: ${name}`);
  const output = ts.transpileModule(`const callback = ${body.getText(app)};`, {
    compilerOptions: { target: ts.ScriptTarget.ES2022 }
  }).outputText;
  return new Function(...Object.keys(bindings), `${output}; return callback;`)(...Object.values(bindings));
}

type Project = { id: number; source: "fixture" | "local" };
type Update<T> = T | ((previous: T) => T);
const updated = <T,>(previous: T, value: Update<T>): T => typeof value === "function" ? (value as (value: T) => T)(previous) : value;
const help: WorkspaceRoute = { ...INITIAL_WORKSPACE_ROUTE, primaryView: "settings", settingsView: "learning", rightPaneView: "inspector", selectedProjectId: 7 };
const files: WorkspaceRoute = { ...help, primaryView: "project", projectView: "files" };
const destinations: LearningDestination[] = [{ kind: "project", view: "files" }, { kind: "review" }];
const firstChat: SessionDiscoveryCandidate = {
  path: "fixture://chats/first", displayName: "First chat", sourceKind: "codex_sessions", sourceLabel: "ChatGPT",
  sessionKind: "ChatGPT", confidence: "High", linkedProjectPaths: [], linkedRegisteredProjectIds: [7], association: "registered_project"
};

function harness(initial: WorkspaceRoute, projects: Project[] = [{ id: 7, source: "fixture" }], loadStatus: ProjectLoadStatus = "ready") {
  const state = {
    route: { ...initial }, back: [] as WorkspaceRoute[], forward: [] as WorkspaceRoute[],
    session: null as SessionDiscoveryCandidate | null, fileNodeId: undefined as number | undefined,
    tabs: [101, 102], status: ""
  };
  const loadProjectData = vi.fn().mockResolvedValue(undefined);
  const beginProject = vi.fn();
  const selectionSeq = { current: 0 };
  const historyNavigationSeq = { current: 0 };
  const discoveryConversationListRef = { current: null as DiscoveryConversationList | null };
  const invalidateShellOpenIntent = vi.fn(() => { historyNavigationSeq.current += 1; });
  const routeSetter = <K extends keyof WorkspaceRoute>(key: K) => (value: WorkspaceRoute[K]) => { state.route[key] = value; };

  function render() {
    const bindings: Record<string, unknown> = {
      ...state.route, projects, projectWorkspace: { loadStatus }, selectedProjectActivation,
      sameWorkspaceRoute, shouldRecordWorkspaceRoute, workspaceRouteStatusText,
      statusWithSidebarNote, filesTabHidesSidebarRef: { current: false },
      isDemoProject: (project: Project) => project.source === "fixture",
      // A project whose folder is gone is marked missing by the folder watcher.
      projectWatchStatus: (project: Project & { missing?: boolean }) => project.missing ? { state: "missing" } : null,
      loadProjectData, beginProject, invalidateShellOpenIntent, selectionSeq, historyNavigationSeq,
      planJobId: null, manualPreviewClearProjectRef: { current: null }, shellViewerRef: { current: null },
      setPrimaryView: routeSetter("primaryView"), setProjectView: routeSetter("projectView"),
      setDiscoverView: routeSetter("discoverView"), setSettingsView: routeSetter("settingsView"),
      setRightPaneView: routeSetter("rightPaneView"), setSelectedProjectId: routeSetter("selectedProjectId"),
      setViewBackStack: (value: Update<WorkspaceRoute[]>) => { state.back = updated(state.back, value); },
      setViewForwardStack: (value: Update<WorkspaceRoute[]>) => { state.forward = updated(state.forward, value); },
      viewBackStack: state.back, viewForwardStack: state.forward, backStack: [], forwardStack: [], preview: null,
      previewSession: state.session, historyFileNodeId: state.fileNodeId, discoveryConversationListRef,
      setPreviewSession: (value: SessionDiscoveryCandidate | null) => { state.session = value; },
      setPreview: () => { state.fileNodeId = undefined; },
      openNodeInTree: async (nodeId: number, options: { projectId: number }) => {
        expect(options.projectId).toBe(state.route.selectedProjectId);
        state.fileNodeId = nodeId;
      },
      setStatusText: (value: string) => { state.status = value; },
      setTabs: (value: number[]) => { state.tabs = value; }
    };
    for (const name of [
      "setProjectSidebarFocus", "setFolderExplanation", "setRelationships", "setRelationshipsMembership",
      "setRelationshipsLoading", "setFileOrphanLoading", "setPlanTargetNode", "setOperationPlan", "setRiskReport",
      "setPlanJobId", "setPlanJobStatus", "setPlanLoading", "setBackStack", "setForwardStack",
      "setOrphanMode", "prepareDiscoverScope", "setLearningFocus", "setAddProjectsVisible",
      "showOverview", "showDiscover", "showRecovery"
    ]) bindings[name] = vi.fn();
    for (const name of [
      "currentWorkspaceRoute", "pushWorkspaceRoute", "applyWorkspaceRoute", "selectProject",
      "showProjectWorkspace", "showReview", "selectTourExample", "showSettings", "openLearningDestination",
      "goBack", "goForward", "openSession"
    ]) bindings[name] = callback(name, bindings);
    return bindings as unknown as {
      openLearningDestination: (destination: LearningDestination) => void;
      selectProject: (projectId: number) => void;
      selectTourExample: () => void;
      openSession: (session: SessionDiscoveryCandidate) => void;
      currentWorkspaceRoute: () => WorkspaceRoute;
      goBack: () => Promise<void>;
      goForward: () => Promise<void>;
    };
  }
  return { state, render, loadProjectData, beginProject, discoveryConversationListRef };
}

describe("actual tutorial destination history", () => {
  it.each(destinations)("returns to Help in one Back after repeating $kind Show this step", async (destination) => {
    const h = harness(help);
    h.render().openLearningDestination(destination);
    const destinationRoute = { ...h.state.route };
    expect(h.state.back).toEqual([help]);
    h.render().openLearningDestination(destination);
    expect(h.state.route).toEqual(destinationRoute);
    expect(h.state.back).toEqual([help]);
    await h.render().goBack();
    expect(h.state.route).toEqual(help);
    expect(h.state.forward).toEqual([destinationRoute]);
    await h.render().goForward();
    expect(h.state.route).toEqual(destinationRoute);
  });

  it.each(destinations)("preserves Forward when Show this step is already at $kind", async (destination) => {
    const current = { ...files, primaryView: destination.kind === "review" ? "review" as const : "project" as const };
    const h = harness(current);
    h.state.forward = [help];
    h.render().openLearningDestination(destination);
    expect(h.state.route).toEqual(current);
    expect(h.state.back).toEqual([]);
    expect(h.state.forward).toEqual([help]);
    await h.render().goForward();
    expect(h.state.route).toEqual(help);
  });

  it("records real workspace changes once and restores their exact snapshots", async () => {
    const h = harness(files);
    h.render().openLearningDestination({ kind: "project", view: "sessions" });
    const sessions = { ...files, projectView: "sessions" as const };
    expect(h.state.route).toEqual(sessions);
    expect(h.state.back).toEqual([files]);
    h.render().openLearningDestination({ kind: "review" });
    expect(h.state.route).toEqual({ ...sessions, primaryView: "review" });
    expect(h.state.back).toEqual([files, sessions]);
    await h.render().goBack();
    expect(h.state.route).toEqual(sessions);
    await h.render().goBack();
    expect(h.state.route).toEqual(files);
  });

  for (const destination of destinations) {
    it.each(["ready", "loading", "idle", "error"] as const)(`retains current-project activation for ${destination.kind} while %s`, (status) => {
      const h = harness(files, undefined, status);
      h.state.session = firstChat;
      h.render().openLearningDestination(destination);
      expect(h.loadProjectData.mock.calls).toEqual(status === "idle" || status === "error" ? [[7]] : []);
      expect(h.beginProject).not.toHaveBeenCalled();
      expect(h.state.tabs).toEqual([101, 102]);
      expect(h.state.session).toBeNull();
      expect(h.state.route.selectedProjectId).toBe(7);
      expect(h.state.route.primaryView).toBe(destination.kind);
      expect(h.state.route.projectView).toBe("files");
    });
  }

  it.each([
    { name: "first real project before demo", projects: [{ id: 7, source: "fixture" }, { id: 9, source: "local" }], expected: 9 },
    { name: "first fixture with no real project", projects: [{ id: 7, source: "fixture" }], expected: 7 },
    { name: "a real project whose folder is there before one whose folder is gone", projects: [{ id: 7, source: "local", missing: true }, { id: 9, source: "local" }], expected: 9 },
    { name: "a real project even when every folder is gone", projects: [{ id: 5, source: "fixture" }, { id: 7, source: "local", missing: true }], expected: 7 }
  ] as const)("keeps the no-selection fallback: $name", ({ projects, expected }) => {
    const origin = { ...help, selectedProjectId: null };
    const h = harness(origin, [...projects]);
    h.render().openLearningDestination({ kind: "project", view: "files" });
    expect(h.state.route).toEqual({ ...files, selectedProjectId: expected });
    expect(h.beginProject).toHaveBeenCalledExactlyOnceWith(expected);
    expect(h.state.back).toEqual([origin]);
  });

  it("falls back when the formerly selected project no longer belongs to the catalog", () => {
    const h = harness({ ...help, selectedProjectId: 99 });
    h.render().openLearningDestination({ kind: "review" });
    expect(h.beginProject).toHaveBeenCalledExactlyOnceWith(7);
    expect(h.state.route.selectedProjectId).toBe(7);
    expect(h.state.route.primaryView).toBe("review");
    expect(h.state.back).toHaveLength(1);
  });

  it.each(["selectProject", "selectTourExample"] as const)("does not change the normal %s selection of Context", (selection) => {
    const h = harness(files, undefined, "error");
    const callbacks = h.render();
    if (selection === "selectProject") callbacks.selectProject(7);
    else callbacks.selectTourExample();
    expect(h.state.route).toEqual({ ...files, projectView: "context" });
    expect(h.state.back).toEqual([files]);
    expect(h.loadProjectData).toHaveBeenCalledExactlyOnceWith(7);
  });
});

describe("reader destinations in workspace history", () => {
  it("restores the conversation results that opened a reader while keeping its filter local to history", async () => {
    const origin = { ...files, primaryView: "discover" as const, discoverView: "projects" as const, rightPaneView: "search" as const };
    const h = harness(origin);
    const list = { query: "review", collapsedGroups: { Claude: true } };
    h.discoveryConversationListRef.current = list;
    expect(h.render().currentWorkspaceRoute()).toEqual(origin);
    h.render().openSession(firstChat);
    h.discoveryConversationListRef.current = null; // The list has unmounted.
    await h.render().goBack();
    expect(h.state.route).toEqual(origin);
    expect(h.discoveryConversationListRef.current).toEqual(list);
    await h.render().goForward();
    expect(h.state.session).toEqual(firstChat);
  });

  it("returns to the indexed file and its project after switching projects", async () => {
    const h = harness(files, [{ id: 7, source: "fixture" }, { id: 9, source: "fixture" }]);
    h.state.fileNodeId = 230;
    h.render().selectProject(9);
    expect(h.state.fileNodeId).toBeUndefined();
    await h.render().goBack();
    expect(h.state.route).toEqual(files);
    expect(h.state.fileNodeId).toBe(230);
    await h.render().goForward();
    expect(h.state.route.selectedProjectId).toBe(9);
    expect(h.state.route.projectView).toBe("context");
  });

  it("retraces different conversations without storing their metadata in the startup route", async () => {
    const h = harness({ ...files, projectView: "sessions" });
    const second = { ...firstChat, path: "fixture://chats/second", displayName: "Second chat" };
    h.render().openSession(firstChat);
    h.render().openSession(second);
    h.render().openSession(second);
    expect(h.state.back).toHaveLength(2);
    expect(h.render().currentWorkspaceRoute()).toEqual({ ...files, projectView: "sessions" });
    await h.render().goBack();
    expect(h.state.session).toEqual(firstChat);
    await h.render().goBack();
    expect(h.state.session).toBeNull();
    await h.render().goForward();
    expect(h.state.session).toEqual(firstChat);
    await h.render().goForward();
    expect(h.state.session).toEqual(second);
  });
});
