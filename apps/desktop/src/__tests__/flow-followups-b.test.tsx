// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import { navCountBadgeText, PrimaryNavButtons } from "../PrimaryNavigation";
import { projectSidebarSummaryLabel } from "../projectSidebarSummary";
import type { ContextFile } from "../types";
import { overviewSafeManageStep } from "../views/OverviewView";
import { projectDocsTrailFrom, projectDocsTrailPosition } from "../views/ProjectCenterView";
import { previousVersionsVisible } from "../views/project-center/PreviousVersions";

// Wave-2 follow-ups B (the navigation contract): each step leads to the next.

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const appText = read("../App.tsx");
const styles = read("../styles.css");

// Run the real App handlers, not a copy of their logic.
const source = ts.createSourceFile("App.tsx", appText, ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
let appBody: ts.Block | undefined;
const findApp = (node: ts.Node) => {
  if (ts.isFunctionDeclaration(node) && node.name?.text === "App") appBody = node.body;
  ts.forEachChild(node, findApp);
};
findApp(source);
if (!appBody) throw new Error("Missing App");
const body = appBody;

function execute<T>(node: ts.Node, bindings: Record<string, unknown>): T {
  const { outputText } = ts.transpileModule(`const selected = (${node.getText(source)});`, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext, jsx: ts.JsxEmit.React } });
  return new Function(...Object.keys(bindings), `${outputText}\nreturn selected;`)(...Object.values(bindings)) as T;
}

function hookArgument<T>(name: string, bindings: Record<string, unknown>): T {
  const variable = body.statements.filter(ts.isVariableStatement).flatMap((statement) => [...statement.declarationList.declarations])
    .find((item) => ts.isIdentifier(item.name) && item.name.text === name);
  const call = variable?.initializer;
  if (!call || !ts.isCallExpression(call)) throw new Error(`Missing ${name}`);
  return execute(call.arguments[0], bindings);
}

/** Runs the callback of the App effect whose code contains `marker`, with these bindings. */
function effect<T>(marker: string, bindings: Record<string, unknown>): T {
  const call = body.statements.filter(ts.isExpressionStatement).map((statement) => statement.expression)
    .find((expression) => ts.isCallExpression(expression) && expression.expression.getText(source) === "useEffect"
      && Boolean(expression.arguments[0]?.getText(source).includes(marker)));
  if (!call || !ts.isCallExpression(call)) throw new Error(`Missing effect ${marker}`);
  return execute(call.arguments[0], bindings);
}

function jsxHandler(attribute: string, marker: string): ts.Expression {
  let found: ts.Expression | undefined;
  const visit = (node: ts.Node) => {
    if (ts.isJsxAttribute(node) && node.name.getText(source) === attribute && node.initializer && ts.isJsxExpression(node.initializer)
      && node.initializer.expression?.getText(source).includes(marker)) found = node.initializer.expression;
    ts.forEachChild(node, visit);
  };
  visit(body);
  if (!found) throw new Error(`Missing ${attribute} handler`);
  return found;
}

const noop = () => undefined;

describe("the out-of-date warning in the status bar carries a Show button", () => {
  it("shows only the out-of-date or missing projects in the sidebar, and says so", () => {
    const setStatusFilter = vi.fn();
    const setQuery = vi.fn();
    const setAppFilter = vi.fn();
    const setStatusText = vi.fn();
    const setPaneCollapsed = vi.fn();
    const setSidebarCollapsed = vi.fn();
    const show = hookArgument<() => void>("showOutOfDateProjects", {
      setProjectSidebarFocus: vi.fn(), setPaneCollapsed, setSidebarCollapsed,
      setProjectQuery: setQuery, setProjectAppFilter: setAppFilter, setProjectStatusFilter: setStatusFilter, setStatusText
    });
    show();
    expect(setStatusFilter).toHaveBeenCalledWith("needs-scan");
    expect(setQuery).toHaveBeenCalledWith("");
    expect(setAppFilter).toHaveBeenCalledWith("all");
    expect(setStatusText).toHaveBeenCalledWith("Showing out-of-date or missing projects.");
    // The sidebar and its project list are opened, not left collapsed.
    expect(setPaneCollapsed.mock.calls[0][0]({ left: true, right: false })).toEqual({ left: false, right: false });
    expect(setSidebarCollapsed.mock.calls[0][0]({ projects: true })).toEqual({ projects: false });
  });

  it("appears only while that warning is what the bar shows, and never during a scan or in Viewer", () => {
    expect(appText).toContain("backgroundStatusText === staleProjectsStatusText\n    && shellViewer === null\n    && standalone.session === null;");
    expect(appText).toContain("`${watcherStatus.staleProjects} project folder${watcherStatus.staleProjects === 1 ? \"\" : \"s\"} out of date`");
    expect(appText).toContain("{outOfDateStatusShown && !primaryRunningScan ? (\n            <button type=\"button\" onClick={showOutOfDateProjects}");
    expect(appText).toContain("!primaryRunningScan && (appRemovalUndo || outOfDateStatusShown) ? \"has-status-action\" : \"\"");
    // The idle bar hides its action slot unless it holds a button.
    const hidden = styles.indexOf(".statusbar.is-idle .statusbar-action-slot {\n  display: none;");
    const shown = styles.indexOf(".statusbar.is-idle.has-status-action .statusbar-action-slot {\n  display: flex;");
    expect(hidden).toBeGreaterThan(-1);
    expect(shown).toBeGreaterThan(hidden);
  });

  it("names the status filter in the sidebar summary, where Clear undoes it", () => {
    expect(projectSidebarSummaryLabel({ matchCount: 3, totalCount: 40, collapsed: false, hiddenCount: 0, statusFilter: "needs-scan" }))
      .toBe("Showing 3 of 40 · out of date or missing");
    expect(projectSidebarSummaryLabel({ matchCount: 3, totalCount: 40, collapsed: false, hiddenCount: 0 }))
      .toBe("Showing 3 of 40");
    expect(projectSidebarSummaryLabel({ matchCount: 3, totalCount: 40, collapsed: false, hiddenCount: 0, statusFilter: "all" }))
      .toBe("Showing 3 of 40");
  });
});

describe("waiting requests from AI apps show a count on Settings", () => {
  const badge = (bindings: Record<string, unknown>) => hookArgument<() => unknown>("aiRequestsBadge", bindings)();
  const on = { connectorFrontendBuild: true, aiRequestsEnabled: true };

  it("counts only in the AI Connector, only while bigger changes are allowed, and only above zero", () => {
    expect(badge({ ...on, connectorFrontendBuild: false, aiRequestsWaiting: 2 })).toBeNull();
    expect(badge({ ...on, aiRequestsEnabled: false, aiRequestsWaiting: 2 })).toBeNull();
    expect(badge({ ...on, aiRequestsWaiting: 0 })).toBeNull();
    expect(badge({ ...on, aiRequestsWaiting: 1 })).toEqual({
      count: 1,
      label: "1 request from AI apps waiting",
      help: "1 request from AI apps is waiting for you in AI assistance. Nothing happens until you approve."
    });
    expect(badge({ ...on, aiRequestsWaiting: 3 })).toMatchObject({ count: 3, label: "3 requests from AI apps waiting" });
  });

  it("counts only the generic request list: connected apps can no longer send a key (retired 31 Oct 2026)", () => {
    expect(appText).not.toContain("aiKeyRequestsWaiting");
    expect(appText).not.toContain("keySaveRequests");
    expect(appText).toContain("const waiting = aiRequestsWaiting;");
  });

  it("renders on Settings only, with the count in its name and help", () => {
    const settingsBadge = { count: 2, label: "2 requests from AI apps waiting", help: "2 requests from AI apps are waiting for you in AI assistance. Nothing happens until you approve." };
    const html = renderToStaticMarkup(createElement(PrimaryNavButtons, {
      primaryView: "overview", onOverview: noop, onDiscover: noop, onRecovery: noop, onSettings: noop, settingsBadge
    }));
    expect(html.match(/nav-count-badge/g)).toHaveLength(1);
    expect(html).toContain('aria-label="Settings, 2 requests from AI apps waiting"');
    expect(html).toContain("Nothing happens until you approve.");
    expect(html).toContain('<span class="nav-count-badge" aria-hidden="true">2</span>');

    const quiet = renderToStaticMarkup(createElement(PrimaryNavButtons, {
      primaryView: "overview", onOverview: noop, onDiscover: noop, onRecovery: noop, onSettings: noop, settingsBadge: { ...settingsBadge, count: 0 }
    }));
    expect(quiet).not.toContain("nav-count-badge");
    expect(quiet).not.toContain("AI apps");
    expect(navCountBadgeText(150)).toBe("99+");
  });

  it("is fed by the existing polling and by the Settings list after an approval or rejection", () => {
    // The App's check and the Connected AI apps list report the same count.
    expect(appText).toContain("setAiRequestsWaiting(pending.length);");
    expect(appText).toContain("onPendingRequestsChange={setAiRequestsWaiting}");
    expect((appText.match(/settingsBadge=\{aiRequestsBadge\}/g) ?? []).length).toBe(3);
    const settings = read("../views/SettingsView.tsx");
    expect(settings).toContain("if (loaded && !loadError) onPendingRequestsChange?.(requests.length);");
    // Permanent deletes AI apps ask for have their own list, so they're left out here.
    expect(settings).toContain("setRequests((await connectorApi.agentRequestsPending()).filter((request) => !isAiPurgeRequest(request)));");
  });
});

describe("with requests from AI apps waiting, Settings opens where they are answered", () => {
  // Settings opens them through openAiRequests, run here as written too.
  const open = (bindings: Record<string, unknown>) => hookArgument<() => void>("openSettingsFromNavigation", {
    ...bindings,
    openAiRequests: hookArgument("openAiRequests", bindings)
  })();
  const shown = { count: 2, label: "2 requests from AI apps waiting", help: "2 requests from AI apps are waiting for you in AI assistance. Nothing happens until you approve." };
  const run = (bindings: Record<string, unknown>) => {
    const openLearningDestination = vi.fn();
    const showSettings = vi.fn();
    const setLearningFocus = vi.fn();
    open({ connectorFrontendBuild: true, aiRequestsBadge: shown, aiRequestsWaiting: 2, settingsView: "appearance", openLearningDestination, showSettings, setLearningFocus, ...bindings });
    return { openLearningDestination, showSettings, setLearningFocus };
  };

  it("opens AI assistance at Connected AI apps when requests to act wait", () => {
    const { openLearningDestination, showSettings } = run({});
    expect(openLearningDestination).toHaveBeenCalledExactlyOnceWith({ kind: "settings", view: "connector", section: "connected-apps" });
    expect(showSettings).not.toHaveBeenCalled();
  });

  it("no longer routes to a card for keys sent by connected apps: that way of sending a key is retired", () => {
    expect(appText).not.toContain('section: "keys"');
    expect(appText).not.toContain('learningFocus?.section !== "keys"');
  });

  it("opens the Settings page used last when nothing waits, and always in Local", () => {
    for (const bindings of [{ aiRequestsBadge: null, aiRequestsWaiting: 0 }, { connectorFrontendBuild: false }]) {
      const { openLearningDestination, showSettings } = run(bindings);
      expect(showSettings).toHaveBeenCalledExactlyOnceWith("appearance");
      expect(openLearningDestination).not.toHaveBeenCalled();
    }
  });

  it("lands on the Connected AI apps section through the same path as a guide's Show me", () => {
    const showSettings = vi.fn();
    const setLearningFocus = vi.fn();
    const openLearningDestination = hookArgument<(destination: unknown) => void>("openLearningDestination", {
      setLearningFocus, showSettings, showOverview: vi.fn(), setAddProjectsVisible: vi.fn(), selectTourExample: vi.fn(),
      showProjectWorkspace: vi.fn(), showDiscover: vi.fn(), showReview: vi.fn(), showRecovery: vi.fn()
    });
    open({ connectorFrontendBuild: true, aiRequestsBadge: shown, aiRequestsWaiting: 1, settingsView: "folders", openLearningDestination, showSettings });
    expect(showSettings).toHaveBeenCalledExactlyOnceWith("connector");
    const focus = setLearningFocus.mock.calls.at(-1)?.[0] as (current: null) => unknown;
    expect(focus(null)).toEqual({ section: "connected-apps", request: 1 });
    // That section is the disclosure holding the list of requests, which opens itself when one waits.
    expect(appText).toContain('<details ref={learningSectionRefs.connectedApps} id="learning-connected-apps"');
    expect(read("../views/SettingsView.tsx")).toContain("// A waiting request is the first thing to see: open the section that holds this panel.");
  });

  it("is what all three Settings buttons use: the sidebar, the top bar and the Menu", () => {
    expect((appText.match(/onSettings=\{openSettingsFromNavigation\}/g) ?? []).length).toBe(3);
    expect(appText).not.toContain("onSettings={() => showSettings(settingsView)}");
  });
});

describe("the notice that an AI app is asking for approval opens where its request is answered", () => {
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  // The App's own request check, away from Settings, with the real routing behind Review.
  const notice = async (actions: { id: number; agentName: string }[]) => {
    const routing = { openLearningDestination: vi.fn(), showSettings: vi.fn(), setLearningFocus: vi.fn() };
    const showMoment = vi.fn();
    const window = {
      addEventListener: noop, removeEventListener: noop, dispatchEvent: () => true,
      setTimeout: vi.fn(() => 1), clearTimeout: vi.fn()
    };
    const stop = effect<() => () => void>("await connectorApi.agentRequestsPending()", {
      connectorFrontendBuild: true, aiRequestsEnabled: true, aiRequestIdsSeen: { current: new Set<number>() },
      requireConnectorApi: async () => ({ agentRequestsPending: async () => actions }),
      setAiRequestsWaiting: noop, window, AI_REQUESTS_CHANGED_EVENT: "codehangar-ai-requests-changed", Event,
      aiSettingsOnScreenRef: { current: false }, showMoment,
      openAiRequestsRef: { current: hookArgument("openAiRequests", routing) },
      openLearningDestinationRef: { current: routing.openLearningDestination }
    })();
    await settle();
    stop();
    expect(showMoment).toHaveBeenCalledTimes(1);
    const moment = showMoment.mock.calls[0][0] as { title: string; action: { label: string; run: () => void } };
    expect(moment.action.label).toBe("Review");
    moment.action.run();
    return { moment, ...routing };
  };

  it("opens Connected AI apps, where every request waits (a key an app asks you to type too)", async () => {
    const { moment, openLearningDestination, showSettings } = await notice([{ id: 3, agentName: "Cursor" }]);
    expect(moment.title).toBe("Cursor is asking for your approval");
    expect(openLearningDestination).toHaveBeenCalledExactlyOnceWith({ kind: "settings", view: "connector", section: "connected-apps" });
    expect(showSettings).not.toHaveBeenCalled();
  });
});

describe("answering a request updates the count on Settings at once", () => {
  const EVENT = "codehangar-ai-requests-changed";
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  // The App's own request check, run with a fake window and a fake connector.
  const start = ({ slowFirst = false } = {}) => {
    const target = new EventTarget();
    const timers = new Map<number, () => void>();
    let nextTimer = 1;
    const window = {
      addEventListener: target.addEventListener.bind(target),
      removeEventListener: target.removeEventListener.bind(target),
      dispatchEvent: target.dispatchEvent.bind(target),
      setTimeout: vi.fn((run: () => void) => { timers.set(nextTimer, run); return nextTimer++; }),
      clearTimeout: vi.fn((id: number) => { timers.delete(id); })
    };
    const lists = { actions: [{ id: 7, agentName: "Claude" }] as { id: number; agentName: string }[] };
    let release: () => void = () => undefined;
    const connectorApi = {
      agentRequestsPending: vi.fn(async () => lists.actions)
    };
    if (slowFirst) {
      connectorApi.agentRequestsPending.mockImplementationOnce(() => new Promise((resolve) => { release = () => resolve(lists.actions); }));
    }
    const counts = { actions: vi.fn() };
    const stop = effect<() => () => void>("await connectorApi.agentRequestsPending()", {
      connectorFrontendBuild: true, aiRequestsEnabled: true, aiRequestIdsSeen: { current: new Set<number>() },
      requireConnectorApi: async () => connectorApi, setAiRequestsWaiting: counts.actions,
      window, AI_REQUESTS_CHANGED_EVENT: EVENT, Event,
      aiSettingsOnScreenRef: { current: true }, showMoment: vi.fn(), openLearningDestinationRef: { current: vi.fn() }
    })();
    return { target, timers, lists, connectorApi, counts, stop, release: () => release() };
  };

  it("reads again the moment a request is closed elsewhere, not at its next 20-second round", async () => {
    const check = start();
    await settle();
    expect(check.counts.actions).toHaveBeenLastCalledWith(1);
    // Finding the request, it told the page, and did not answer its own message.
    expect(check.connectorApi.agentRequestsPending).toHaveBeenCalledTimes(1);
    expect([...check.timers.keys()]).toEqual([1]);

    // The request is closed (a finished permanent delete settles it) and the same message is sent.
    check.lists.actions = [];
    check.target.dispatchEvent(new Event(EVENT));
    await settle();
    expect(check.connectorApi.agentRequestsPending).toHaveBeenCalledTimes(2);
    expect(check.counts.actions).toHaveBeenLastCalledWith(0);
    // The waiting 20-second round was replaced by a new one, not doubled.
    expect([...check.timers.keys()]).toEqual([2]);
    check.stop();
  });

  it("runs one check at a time: answers during a check ask for exactly one more", async () => {
    const check = start({ slowFirst: true });
    await settle();
    check.target.dispatchEvent(new Event(EVENT));
    check.target.dispatchEvent(new Event(EVENT));
    expect(check.connectorApi.agentRequestsPending).toHaveBeenCalledTimes(1);
    check.release();
    await settle();
    await settle();
    expect(check.connectorApi.agentRequestsPending).toHaveBeenCalledTimes(2);
    expect(check.timers.size).toBe(1);
    check.stop();
  });

  it("stops listening when it ends", async () => {
    const check = start();
    await settle();
    check.stop();
    check.target.dispatchEvent(new Event(EVENT));
    await settle();
    expect(check.connectorApi.agentRequestsPending).toHaveBeenCalledTimes(1);
    expect(check.timers.size).toBe(0);
  });

  it("gets a request to act from the Connected AI apps list straight after it is approved or rejected", () => {
    const settings = read("../views/SettingsView.tsx");
    expect(settings).toMatch(/const finishApprove = async[\s\S]*?await connectorApi\.agentRequestResolve\(request\.id, true, inputs\);[\s\S]*?await reloadRequests\(\);/);
    expect(settings).toMatch(/const rejectRequest = async[\s\S]*?await connectorApi\.agentRequestResolve\(request\.id, false, \{\}\);[\s\S]*?await reloadRequests\(\);/);
    expect(settings).toContain("if (loaded && !loadError) onPendingRequestsChange?.(requests.length);");
    expect(appText).toContain("onPendingRequestsChange={setAiRequestsWaiting}");
  });
});

describe("a doc opened from Project docs leads to the next one", () => {
  const doc = (nodeId: number, displayName: string, projectId = 4) => ({ nodeId, projectId, displayName } as ContextFile);
  const shown = [doc(10, "README.md"), doc(11, "AGENTS.md"), doc(12, "CLAUDE.md"), doc(99, "Other.md", 8)];

  it("keeps the list as shown, for this project only", () => {
    const trail = projectDocsTrailFrom(4, shown);
    expect(trail?.docs.map((item) => item.displayName)).toEqual(["README.md", "AGENTS.md", "CLAUDE.md"]);
    expect(projectDocsTrailFrom(4, [doc(10, "README.md")])).toBeNull();
  });

  it("says where the open doc sits, what came before and what comes next", () => {
    const trail = projectDocsTrailFrom(4, shown);
    expect(projectDocsTrailPosition(trail, { nodeId: 10, projectId: 4 })).toEqual({ position: 1, total: 3, previous: null, next: { nodeId: 11, displayName: "AGENTS.md" } });
    expect(projectDocsTrailPosition(trail, { nodeId: 11, projectId: 4 })).toEqual({ position: 2, total: 3, previous: { nodeId: 10, displayName: "README.md" }, next: { nodeId: 12, displayName: "CLAUDE.md" } });
    expect(projectDocsTrailPosition(trail, { nodeId: 12, projectId: 4 })).toEqual({ position: 3, total: 3, previous: { nodeId: 11, displayName: "AGENTS.md" }, next: null });
    // A file that isn't in the list, or another project's file, ends the bar.
    expect(projectDocsTrailPosition(trail, { nodeId: 50, projectId: 4 })).toBeNull();
    expect(projectDocsTrailPosition(trail, { nodeId: 11, projectId: 8 })).toBeNull();
    expect(projectDocsTrailPosition(null, { nodeId: 11, projectId: 4 })).toBeNull();
  });

  it("is wired from the Project docs cards into the reader", () => {
    const home = read("../views/ProjectHomeViews.tsx");
    expect(home).toContain("onClick={() => onOpen(file.nodeId, file.projectId, displayedFiles)}");
    const center = read("../views/ProjectCenterView.tsx");
    expect(center).toContain("onOpen={openFromProjectDocs}");
    expect(center).toContain('<nav className="project-docs-trail" aria-label="Project docs reading list">');
    expect(center).toContain("onClick={() => setProjectView(\"context\")} data-help=\"Go back to the list of project docs. Nothing changes.\"");
    expect(center).toContain("Opening it only reads it.");
    // Previous opens the doc before this one the same read-only way as Next.
    expect(center).toContain("onClick={() => void openNodeInTree(docsTrailPosition.previous!.nodeId, docsTrail.projectId)}");
    expect(center).toContain("data-help={`Open the previous project doc, ${docsTrailPosition.previous.displayName}. Opening it only reads it.`}");
    expect(center).toContain('<ChevronLeft size={14} aria-hidden="true" /> Previous');
  });
});

describe("Previous versions shows only when the file has some; Check this file is always there", () => {
  it("hides an empty Previous versions, but not an open comparison", () => {
    expect(previousVersionsVisible(0, false)).toBe(false);
    expect(previousVersionsVisible(2, false)).toBe(true);
    expect(previousVersionsVisible(0, true)).toBe(true);
    expect(previousVersionsVisible(0, false, true)).toBe(true);
    // Recovery's "Open file" card goes with it instead of standing empty.
    expect(styles).toContain(".recovery-file-history:not(:has(.previous-versions)) {\n  display: none;");
  });

  it("keeps Check this file collapsed by default in every place it appears", () => {
    const checks = read("../views/project-center/CorrectionChecks.tsx");
    expect(checks).toMatch(/function CorrectionChecksForFile[\s\S]*?const \[expanded, setExpanded\] = useState\(false\);/);
    const pane = read("../views/project-center/PreviewPane.tsx");
    expect((pane.match(/<CorrectionChecks /g) ?? []).length).toBe(2);
  });
});

describe("the exact AI request is shown open before any send", () => {
  it("is not tucked inside a closed toggle in Explain with AI or the project summary", () => {
    for (const file of ["../views/AiAssist.tsx", "../views/ProjectAiSummary.tsx"]) {
      const text = read(file);
      expect(text).not.toContain('<details className="ai-send-disclosure-raw">');
      expect(text).not.toContain("Show the exact request");
      const title = text.indexOf('<strong className="ai-send-disclosure-raw-title">The exact request</strong>');
      const raw = text.indexOf("<pre>{disclosure.requestBody}</pre>");
      const summary = text.indexOf("<AiRequestSummary");
      expect(summary, `${file} no longer shows the request summary`).toBeGreaterThan(-1);
      expect(title).toBeGreaterThan(summary);
      expect(raw).toBeGreaterThan(title);
      expect(text.indexOf("Send", raw)).toBeGreaterThan(raw);
      // The address stays open; the method and transport wording sit under a closed Technical details.
      expect(text).toContain("<strong>Goes to {disclosure.url}</strong>");
      expect(text).not.toContain("Technical details: {disclosure.transport}");
      expect(text).not.toContain("<strong>{disclosure.method} {disclosure.url}</strong>");
      const tech = text.indexOf('<details className="ai-send-disclosure-tech">');
      expect(tech).toBeGreaterThan(raw);
      expect(text.indexOf("{disclosure.method} · {disclosure.transport}")).toBeGreaterThan(tech);
    }
  });

  it("shows the second opinion's exact request under its plain summary, above the send button", () => {
    const jev = read("../views/DecisionProviderReview.tsx");
    const summary = jev.indexOf("<strong>What will be sent:</strong>");
    const title = jev.indexOf('<p className="ai-send-disclosure-raw-title">The exact request</p>');
    const raw = jev.indexOf("{preview.requestBody}</pre>");
    const send = jev.indexOf(">{copy.send}</button>");
    expect(summary).toBeGreaterThan(-1);
    expect(title).toBeGreaterThan(summary);
    expect(raw).toBeGreaterThan(title);
    expect(send).toBeGreaterThan(raw);
  });
});

describe("the Overview Review & clean step starts the cleanup check", () => {
  const handler = (bindings: Record<string, unknown>) => execute<() => void>(jsxHandler("onOpenSafeManage", "projectFlowActions"), bindings);

  it("checks the whole selected project through the same keep-if-exists path as Disk space", () => {
    const start = vi.fn();
    const showReview = vi.fn();
    handler({ selectedProjectId: 4, selectedProject: { id: 4 }, projectFlowActions: { startProjectCleanupCheck: start }, showReview, focusProjectPicker: vi.fn() })();
    expect(start).toHaveBeenCalledTimes(1);
    expect(showReview).not.toHaveBeenCalled();
    // That path keeps a check of this whole project that exists or is loading.
    expect(appText).toContain("const alreadyChecked = planTargetNode === null\n          && (planLoading || operationPlan?.target.nodeId === selectedProject.id);");
    expect(appText).toContain("if (!alreadyChecked) void buildPreviewPlan(selectedProject.id);");
    expect(overviewSafeManageStep(4).help).toContain("A whole-project check you already made is kept");
    expect(overviewSafeManageStep(4).help).not.toContain("keeping a check already made");
    expect(overviewSafeManageStep(4).help).toContain("Checking changes nothing");
  });

  it("asks for a project first, and only opens Review & clean where no check path exists", () => {
    const focusProjectPicker = vi.fn();
    const showReview = vi.fn();
    handler({ selectedProjectId: null, selectedProject: null, projectFlowActions: {}, showReview, focusProjectPicker })();
    expect(focusProjectPicker).toHaveBeenCalledTimes(1);
    expect(showReview).not.toHaveBeenCalled();
    handler({ selectedProjectId: 4, selectedProject: { id: 4 }, projectFlowActions: {}, showReview, focusProjectPicker })();
    expect(showReview).toHaveBeenCalledTimes(1);
  });
});
