import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ErrorBoundary, PANEL_CLOSE_HELP, PANEL_ERROR_TITLE, PanelBoundary, TOUR_PANEL_CLOSE_HELP, keepCaughtErrorsOutOfLogs } from "../ErrorBoundary";
import { InspectorPane, ProjectWorkspace, Sidebar, ToolWorkspace } from "../WorkspaceShell";
import { beginFileWrite, setEditCloseReady, setEditClosing } from "../editLifecycle";
import { dispatchFileDraft, getFileDraftSnapshot } from "../fileDraftStore";
import { discardAllValueDrafts, getValueDraftSnapshot, setValueDraft } from "../valueDrafts";
import { INITIAL_VIEWER_STATE, viewerReducer, type ViewerAction } from "../standalone/standaloneSession";
import { viewerDraftStampsAfterReopen } from "../standalone/viewerDraftStamps";
import { mirrorViewerState, viewerStateAfterReopen } from "../standalone/viewerRecoveryStore";
import { setDraftStamp } from "../views/StandaloneDocumentView";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

beforeEach(() => {
  setEditClosing(false);
  setEditCloseReady(true);
  dispatchFileDraft({ type: "discard-all" });
  discardAllValueDrafts();
  mirrorViewerState(INITIAL_VIEWER_STATE);
});

function renderFailure(message = "Synthetic display error") {
  const boundary = new ErrorBoundary({ children: <span>Normal interface</span> });
  boundary.state = { error: new Error(message) };
  return renderToStaticMarkup(boundary.render());
}

describe("display-error recovery", () => {
  it.each([
    "Failed to fetch dynamically imported module: http://127.0.0.1:4173/src/views/OverviewView.tsx",
    "error loading dynamically imported module: http://localhost/module.js",
    "Importing a module script failed.",
    "Loading chunk 7 failed.",
    "Loading CSS chunk 7 failed."
  ])("explains cached module failures instead of promising a same-window repair: %s", (message) => {
    const markup = renderFailure(message);
    expect(markup).toContain("Part of the screen didn&#x27;t load");
    expect(markup).toContain("press Full reload to load them fresh");
    expect(markup).toContain("can&#x27;t fix a part that failed to load");
    expect(markup).toContain("copy their text below before a full reload");
    // A cached module failure is never promised a same-window repair.
    expect(markup).not.toContain("Try Reopen first.");
  });

  it("keeps ordinary render errors distinct from unavailable modules", () => {
    const markup = renderFailure();
    expect(markup).toContain("Something went wrong on this screen");
    expect(markup).toContain("Try Reopen first.");
    expect(markup).not.toContain("failed to load");
  });

  it("blocks the actual reopen handler during writes and leaves both draft stores intact", () => {
    dispatchFileDraft({ type: "open", file: { projectId: 1, nodeId: 2, displayName: "README.md", baseline: "Original" } });
    dispatchFileDraft({ type: "change", key: "1:2", text: "Unsaved file" });
    const value = { id: "json:1:2", path: "count", label: "Count", kind: "number", displayValue: "1", rawValue: "1", startByte: 1, endByte: 2 };
    setValueDraft(1, { nodeId: 3, path: "config.json", format: "json", sourceHash: "baseline", values: [value] }, value, "2");
    const files = getFileDraftSnapshot();
    const values = getValueDraftSnapshot();
    const boundary = new ErrorBoundary({ children: <span>Normal interface</span> });
    boundary.state = { error: new Error("Synthetic display error") };
    const setState = vi.spyOn(boundary, "setState").mockImplementation(() => undefined);
    const finish = beginFileWrite("Saving notes.md");
    try {
      boundary.reopen();
      expect(setState).not.toHaveBeenCalled();
    } finally { finish(); }
    boundary.reopen();
    expect(setState).toHaveBeenCalledExactlyOnceWith({ error: null });
    expect(getFileDraftSnapshot()).toBe(files);
    expect(getValueDraftSnapshot()).toBe(values);
    expect(renderFailure()).toContain("Unsaved file");
    expect(renderFailure()).toContain("Unsaved text: count in config.json (project 1)");
  });

  it("offers recovery of the actual unsaved text without storing it outside this WebView", () => {
    dispatchFileDraft({ type: "open", file: { projectId: 1, nodeId: 2, displayName: "README.md", baseline: "Original" } });
    dispatchFileDraft({ type: "change", key: "1:2", text: "Kept draft <not markup>" });
    const markup = renderFailure();
    expect(markup).toContain(">Reopen</button>");
    expect(markup).toContain(">Full reload</button>");
    expect(markup).toContain("Reopen keeps them");
    expect(markup).toContain("Full reload starts fresh and loses them");
    expect(markup).toContain("Unsaved changes you can copy");
    expect(markup).toContain("Kept draft &lt;not markup&gt;");
    expect(getFileDraftSnapshot()["1:2"].text).toBe("Kept draft <not markup>");
  });

  it("disables both recovery actions while an already-started file write is outstanding", () => {
    const finish = beginFileWrite("Saving notes.md");
    try {
      const markup = renderFailure();
      expect(markup.match(/disabled=""/g)).toHaveLength(2);
      expect(markup).toContain("Code Hangar is still saving notes.md.");
    } finally { finish(); }
    expect(renderFailure()).not.toContain('disabled=""');
  });

  it("distinguishes same-name recovered drafts using captured project and path metadata", () => {
    for (const [projectId, projectName] of [[1, "Alpha"], [2, "Beta"]] as const) {
      const projectPath = `C:\\Projects\\${projectName}`;
      dispatchFileDraft({ type: "open", file: { projectId, nodeId: 7, displayName: "README.md", projectName, projectPath, path: `${projectPath}\\README.md`, baseline: "Original" } });
      dispatchFileDraft({ type: "change", key: `${projectId}:7`, text: `${projectName} draft` });
    }
    const markup = renderFailure();
    expect(markup).toContain("README.md in Alpha · C:\\Projects\\Alpha (C:\\Projects\\Alpha\\README.md)");
    expect(markup).toContain("README.md in Beta · C:\\Projects\\Beta (C:\\Projects\\Beta\\README.md)");
    expect(getFileDraftSnapshot()["1:7"].baseline).toBe("Original");
    expect(getFileDraftSnapshot()["2:7"].text).toBe("Beta draft");
  });

  // CH-P1-11: the Viewer's state lives inside App, which a display error
  // unmounts. Its unsaved text is listed here and Reopen brings it back.
  it("lists Viewer text not yet kept as a draft, and Reopen starts the Viewer again with it", () => {
    const key = "c:/notes/todo.md";
    const other = "c:/notes/kept.md";
    const actions: ViewerAction[] = [
      { type: "openFile", path: "C:\\notes\\kept.md", resolved: true, seq: 1 },
      { type: "draftStart", key: other, baseline: "a\n", baselineHash: "h-a" },
      { type: "draftChange", key: other, text: "kept already\n" },
      { type: "draftKept", key: other, text: "kept already\n" },
      { type: "openFile", path: "C:\\notes\\todo.md", resolved: true, seq: 2, mode: "edit" },
      { type: "editOn", key },
      { type: "draftStart", key, baseline: "# Todo\n", baselineHash: "h-todo" },
      { type: "draftChange", key, text: "# Todo\nViewer typing <b>\n" },
      { type: "docLoading", key, seq: 3 }
    ];
    mirrorViewerState(actions.reduce(viewerReducer, INITIAL_VIEWER_STATE));

    const markup = renderFailure();
    expect(markup).toContain("Reopen keeps them");
    expect(markup).toContain("1 unsaved change.");
    expect(markup).toContain("Unsaved text: todo.md in the Viewer (C:\\notes\\todo.md)");
    expect(markup).toContain("Viewer typing &lt;b&gt;");
    // Text already kept as a draft is in Code Hangar's data folder: not listed.
    expect(markup).not.toContain("kept already");

    const reopened = viewerStateAfterReopen();
    expect(reopened.session?.drafts[key].text).toBe("# Todo\nViewer typing <b>\n");
    expect(reopened.session?.drafts[other].kept).toBe("kept already\n");
    expect(reopened.session?.editOn[key]).toBe(true);
    // A read the gone Viewer started runs again.
    const tab = reopened.session?.tabs.find((candidate) => candidate.key === key);
    expect(tab?.loading).toBe(false);
    expect(tab?.needsLoad).toBe(true);

    const hook = readFileSync(new URL("../standalone/useStandaloneSession.ts", import.meta.url), "utf8") as string;
    expect(hook).toContain("useReducer(viewerReducer, INITIAL_VIEWER_STATE, viewerStateAfterReopen)");
    expect(hook).toMatch(/useLayoutEffect\(\(\) => \{\s*mirrorViewerState\(state\);/);
  });

  it("with no Viewer open, Reopen starts with no Viewer", () => {
    expect(viewerStateAfterReopen()).toBe(INITIAL_VIEWER_STATE);
  });

  // Review of 26 Sep: after Reopen the save must still name the draft this
  // Viewer kept, or the backend keeps a draft identical to the saved text.
  it("Reopen keeps the stamp of the draft this Viewer kept, so a save still deletes it", () => {
    const key = "c:/notes/todo.md";
    const actions: ViewerAction[] = [
      { type: "openFile", path: "C:\\notes\\todo.md", resolved: true, seq: 1, mode: "edit" },
      { type: "draftStart", key, baseline: "# Todo\n", baselineHash: "h-todo" },
      { type: "draftChange", key, text: "# Todo\nmore\n" },
      { type: "draftKept", key, text: "# Todo\nmore\n" }
    ];
    mirrorViewerState(actions.reduce(viewerReducer, INITIAL_VIEWER_STATE));
    const stamps = { current: {} as Record<string, string> };
    setDraftStamp(stamps, key, "2026-09-26T10:00:00Z");
    setDraftStamp(stamps, "c:/notes/closed.md", "2026-09-26T09:00:00Z");
    // The mounted Viewer is gone; a new one starts from the mirror.
    stamps.current = {};
    expect(viewerDraftStampsAfterReopen()).toEqual({ [key]: "2026-09-26T10:00:00Z" });
    setDraftStamp({ current: { [key]: "2026-09-26T10:00:00Z" } }, key, null);
    expect(viewerDraftStampsAfterReopen()).toEqual({});
    // A Viewer that was closed brings back no stamps.
    setDraftStamp(stamps, key, "2026-09-26T11:00:00Z");
    mirrorViewerState(INITIAL_VIEWER_STATE);
    expect(viewerDraftStampsAfterReopen()).toEqual({});

    const view = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8") as string;
    expect(view).toContain("const draftStampRef = useRef<Record<string, string>>(viewerDraftStampsAfterReopen());");
    expect(view).not.toMatch(/draftStampRef\.current\[[^\]]+\] = /);
    expect(view).not.toContain("delete draftStampRef.current");
  });
});

// UI-8: a render error in one pane or layer shows a small card there; the
// window-level ErrorBoundary stays as the last resort.
describe("per-panel error boundaries", () => {
  function failingPanel(props: Partial<ConstructorParameters<typeof PanelBoundary>[0]> = {}, message = "Synthetic panel error") {
    const boundary = new PanelBoundary({ children: <span>Panel</span>, ...props });
    boundary.state = { error: new Error(message), escalate: false, seenResetKey: props.resetKey };
    return boundary;
  }

  it("shows a small card with Try again and Show recovery screen, and no Close inside a pane", () => {
    const markup = renderToStaticMarkup(failingPanel().render());
    expect(markup).toContain('role="alert"');
    expect(markup).toContain(PANEL_ERROR_TITLE);
    expect(markup).toContain(">Try again</button>");
    expect(markup).toContain('data-help="Shows this panel again. Your unsaved changes are kept."');
    expect(markup).toContain(">Show recovery screen</button>");
    expect(markup).toContain('data-help="Opens the full recovery screen. Your unsaved changes are listed there to copy."');
    expect(markup).not.toContain("Full reload");
    expect(markup).not.toContain("Close</button>");
    expect(markup).not.toContain("panel-error floating");
  });

  it("offers Close on a floating layer, with help that says what Close does", () => {
    const panel = renderToStaticMarkup(failingPanel({ floating: true, onClose: () => undefined }).render());
    expect(panel).toContain('class="panel-error floating"');
    expect(panel).toContain(">Close</button>");
    expect(panel).toContain(`data-help="${PANEL_CLOSE_HELP}"`);
    const tour = renderToStaticMarkup(failingPanel({ floating: true, onClose: () => undefined, closeHelp: TOUR_PANEL_CLOSE_HELP }).render());
    expect(tour).toContain("Closes the tour. You can replay it from Settings › Help &amp; tutorials.");
  });

  it("clears its error when the panel moves to another project, tab, file or tool", () => {
    const error = new Error("x");
    expect(PanelBoundary.getDerivedStateFromProps({ resetKey: "b", children: null }, { error, escalate: true, seenResetKey: "a" }))
      .toEqual({ error: null, escalate: false, seenResetKey: "b" });
    expect(PanelBoundary.getDerivedStateFromProps({ resetKey: "a", children: null }, { error, escalate: false, seenResetKey: "a" })).toBeNull();
    expect(PanelBoundary.getDerivedStateFromError(error)).toEqual({ error });
  });

  it("hands a part that failed to load to the window-level screen, which can explain it", () => {
    expect(() => failingPanel({}, "Loading chunk 7 failed.").render()).toThrow("Loading chunk 7 failed.");
  });

  it("hands the error to the window-level screen when the person asks for it", () => {
    const boundary = failingPanel();
    const setState = vi.spyOn(boundary, "setState").mockImplementation(() => undefined);
    boundary.showRecovery();
    expect(setState).toHaveBeenCalledWith({ escalate: true });
    boundary.state = { ...boundary.state, escalate: true };
    expect(() => boundary.render()).toThrow("Synthetic panel error");
  });

  it("waits for a write in progress before Try again, and names the write", () => {
    const boundary = failingPanel();
    const setState = vi.spyOn(boundary, "setState").mockImplementation(() => undefined);
    const finish = beginFileWrite("Saving notes.md");
    try {
      boundary.retry();
      expect(setState).not.toHaveBeenCalled();
      const markup = renderToStaticMarkup(boundary.render());
      expect(markup.match(/disabled=""/g)).toHaveLength(1);
      expect(markup).toContain("Code Hangar is still saving notes.md. Try again waits until it finishes.");
    } finally { finish(); }
    boundary.retry();
    expect(setState).toHaveBeenCalledWith({ error: null });
  });

  it("adds no element around a pane that works", () => {
    expect(renderToStaticMarkup(createElement(ProjectWorkspace, null, createElement("p", null, "x"))))
      .toBe('<section class="pane center-pane"><p>x</p></section>');
    expect(renderToStaticMarkup(createElement(Sidebar, null, createElement("p", null, "x"))))
      .toBe('<aside class="pane left-pane "><p>x</p></aside>');
    expect(renderToStaticMarkup(createElement(InspectorPane, null, createElement("p", null, "x"))))
      .toBe('<aside class="pane right-pane "><p>x</p></aside>');
    expect(renderToStaticMarkup(createElement(ToolWorkspace, null, createElement("p", null, "x"))))
      .toBe('<aside class="pane right-pane "><p>x</p></aside>');
  });

  it("wraps every pane and the two floating layers, and keeps the window-level boundary", () => {
    const shell = readFileSync(new URL("../WorkspaceShell.tsx", import.meta.url), "utf8") as string;
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    const main = readFileSync(new URL("../main.tsx", import.meta.url), "utf8") as string;
    expect(shell.match(/<PanelBoundary resetKey=\{panelResetKey\}>/g)).toHaveLength(4);
    expect(app).toContain("panelResetKey={sidebarPanelKey}");
    expect(app).toContain("<ProjectWorkspace panelResetKey={centerPanelKey}>");
    expect(app).toContain("panelResetKey={rightPanelKey}");
    expect(app.match(/<PanelBoundary floating onClose=\{skipTour\} closeHelp=\{TOUR_PANEL_CLOSE_HELP\}>/g)).toHaveLength(2);
    // The floating AI panel's card clears when another file or selection is explained
    // (16v finding 4); the key is the panel's own node id + snippet hash, never a path.
    expect(app).toContain('<PanelBoundary floating resetKey={aiExplainKey(aiExplainTarget, "explain")} onClose={() => setAiExplainTarget(null)}>');
    expect(main).toContain("<ErrorBoundary>\n      <App />");
    // React's default would log every caught error raw; the root leaves that copy out.
    expect(main).toContain("{ onCaughtError: keepCaughtErrorsOutOfLogs }");
  });

  it("keeps each pane's Show / Hide button outside its boundary, so a broken collapsed pane can still be opened (16v finding 1)", () => {
    // The collapse button renders before the boundary, as a direct child of the pane,
    // which `.pane-collapsed > :not(.pane-collapse-button)` keeps visible.
    const button = createElement("button", { className: "pane-collapse-button right", type: "button" }, ">");
    const content = createElement("p", null, "details");
    expect(renderToStaticMarkup(createElement(InspectorPane, { collapsed: true, collapseButton: button, children: content })))
      .toBe('<aside class="pane right-pane pane-collapsed"><button class="pane-collapse-button right" type="button">&gt;</button><p>details</p></aside>');
    expect(renderToStaticMarkup(createElement(ToolWorkspace, { collapsed: true, collapseButton: button, children: content })))
      .toBe('<aside class="pane right-pane pane-collapsed"><button class="pane-collapse-button right" type="button">&gt;</button><p>details</p></aside>');
    expect(renderToStaticMarkup(createElement(Sidebar, { collapsed: true, collapseButton: button, children: content })))
      .toBe('<aside class="pane left-pane pane-collapsed"><button class="pane-collapse-button right" type="button">&gt;</button><p>details</p></aside>');
    const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
    expect(styles).toContain(".pane-collapsed > :not(.pane-collapse-button) {\n  display: none !important;");

    const shell = readFileSync(new URL("../WorkspaceShell.tsx", import.meta.url), "utf8") as string;
    expect(shell.match(/\{collapseButton\}\s*<PanelBoundary resetKey=\{panelResetKey\}>/g)).toHaveLength(3);
    // In App, both collapse buttons are built outside the panes and passed in, never as pane children.
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain("collapseButton={sidebarCollapseButton}");
    expect(app).toContain("collapseButton={isProjectLayout ? detailsCollapseButton : undefined}");
    const buttons = [...app.matchAll(/className="pane-collapse-button (?:left|right)"/g)].map((match) => match.index ?? -1);
    expect(buttons).toHaveLength(2);
    const grid = app.indexOf("<WorkspaceGrid ");
    expect(grid).toBeGreaterThan(-1);
    for (const index of buttons) expect(index).toBeLessThan(grid);
  });

  it("moves lost focus to Show recovery screen while Try again is off (16v finding 2)", () => {
    const source = readFileSync(new URL("../ErrorBoundary.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain('ref={pendingWrite ? undefined : focusIfFocusLost} disabled={pendingWrite}');
    expect(source).toContain('className="secondary-button" ref={pendingWrite ? focusIfFocusLost : undefined}');
  });

  it("logs a caught error's raw details in a development build only (16v finding 6)", () => {
    const spy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    try {
      const error = new Error("C:\\Users\\someone\\secret.md");
      keepCaughtErrorsOutOfLogs(error, {}, false);
      expect(spy).not.toHaveBeenCalled();
      keepCaughtErrorsOutOfLogs(error, {}, true);
      expect(spy).toHaveBeenCalledWith("Code Hangar development build: raw caught error", error);
    } finally { spy.mockRestore(); }
    const source = readFileSync(new URL("../ErrorBoundary.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain("dev: boolean = import.meta.env.DEV");
    // The branch is behind import.meta.env.DEV itself, so a release build drops it, and
    // the edition check refuses its text in a release bundle of either edition (16v S1).
    expect(source).toContain('if (import.meta.env.DEV && dev) console.error("Code Hangar development build: raw caught error", error);');
    const editionCheck = readFileSync(new URL("../../../../scripts/check-frontend-edition.mjs", import.meta.url), "utf8") as string;
    expect(editionCheck).toContain('"Code Hangar development build: raw caught error"');
    expect(editionCheck.indexOf("devOnlyLogMarkers")).toBeLessThan(editionCheck.indexOf('if (edition === "local")'));
  });

  it("styles the card under .app-shell with theme tokens, and keeps the floating card above the moments", () => {
    const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
    expect(styles).toMatch(/\n\.app-shell \.panel-error \{[^}]*border: 1px solid var\(--warning\);[^}]*background: var\(--surface\);/);
    expect(styles).toMatch(/\n\.app-shell \.panel-error\.floating \{[^}]*position: fixed;[^}]*bottom: 96px;[^}]*z-index: 61;/);
  });
});
