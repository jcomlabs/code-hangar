// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { AiProviderConfig, FilePreview } from "../types";
import { rewriteDestinationNote } from "../views/RewriteDialog";
import { PreviewPane, hiddenContentsKind } from "../views/project-center/PreviewPane";
import { ChangeAccessDialog } from "../views/project-center/ChangeAccessDialog";
import { RestoreElsewhereHint } from "../views/project-center/PreviousVersions";
import { ProjectTestsElsewhereHint } from "../views/project-center/CorrectionChecks";

// Execute the real App handlers, not a rewritten copy of their logic, so the
// "turning editing on continues the task" chain is pinned by behaviour.
const appFile = "../App.tsx";
const appText = readFileSync(new URL(appFile, import.meta.url), "utf8") as string;
const source = ts.createSourceFile(appFile, appText, ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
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

function callback<T>(name: string, bindings: Record<string, unknown>): T {
  const variable = body.statements.filter(ts.isVariableStatement).flatMap((statement) => [...statement.declarationList.declarations])
    .find((item) => ts.isIdentifier(item.name) && item.name.text === name);
  const call = variable?.initializer;
  if (!call || !ts.isCallExpression(call)) throw new Error(`Missing ${name}`);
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

const project = { id: 4, name: "Payments API", path: "C:/work/payments" };
const other = { id: 9, name: "Docs site", path: "C:/work/docs" };
const target = { nodeId: 12, projectId: 4, label: "Selected text", snippet: "hello" };

function unlockHarness(next: unknown, selectedProjectId: number, changeUnlockTarget = project) {
  let unlocked: number | null = null;
  const bindings = {
    changeUnlockTarget,
    changeUnlockNext: next,
    selectedProjectId,
    setUnlockedChangeProjectId: vi.fn((value: number | null | ((current: number | null) => number | null)) => {
      unlocked = typeof value === "function" ? value(unlocked) : value;
    }),
    setChangeUnlockTarget: vi.fn(),
    setChangeUnlockNext: vi.fn(),
    setStatusText: vi.fn(),
    setPreviewMode: vi.fn(),
    setRewriteTarget: vi.fn(),
    setRewriteFileName: vi.fn(),
    openNodeInTree: vi.fn(async () => undefined),
    openNode: vi.fn(async () => true),
    api: { editingSessionStart: vi.fn(async (_projectId: number) => undefined) },
    backendErrorLine: (error: unknown) => `Couldn't turn on editing: ${String(error)}`
  };
  const unlock = execute<() => Promise<void>>(jsxHandler("onUnlock", "const next = changeUnlockNext"), bindings);
  return { bindings, unlock, unlocked: () => unlocked };
}

describe("turning editing on continues the task that asked for it", () => {
  it("asks Windows once before editing is on, and a No leaves it off", async () => {
    const h = unlockHarness({ kind: "mode", mode: "values" }, project.id);
    await h.unlock();
    expect(h.bindings.api.editingSessionStart).toHaveBeenCalledExactlyOnceWith(project.id);
    const refused = unlockHarness({ kind: "mode", mode: "values" }, project.id);
    refused.bindings.api.editingSessionStart.mockRejectedValueOnce("Cancelled in Windows. Editing stays off.");
    await refused.unlock();
    expect(refused.unlocked()).toBeNull();
    expect(refused.bindings.setPreviewMode).not.toHaveBeenCalled();
    expect(refused.bindings.setStatusText).toHaveBeenCalledWith(expect.stringContaining("Editing stays off"));
  });

  it("opens the pressed mode right after editing is turned on", async () => {
    const h = unlockHarness({ kind: "mode", mode: "values" }, project.id);
    await h.unlock();
    expect(h.unlocked()).toBe(project.id);
    expect(h.bindings.setPreviewMode).toHaveBeenCalledExactlyOnceWith("values");
    expect(h.bindings.setChangeUnlockNext).toHaveBeenCalledWith(null);
    expect(h.bindings.setStatusText).toHaveBeenCalledWith(expect.stringContaining("Nothing is saved until you review and save a change"));
  });

  it("opens Suggest a change with the kept selection, but only for the project it belongs to", async () => {
    const h = unlockHarness({ kind: "rewrite", target, fileName: "README.md" }, project.id);
    await h.unlock();
    expect(h.bindings.setRewriteTarget).toHaveBeenCalledExactlyOnceWith(target);
    expect(h.bindings.setRewriteFileName).toHaveBeenCalledExactlyOnceWith("README.md");

    const foreign = unlockHarness({ kind: "rewrite", target: { ...target, projectId: other.id }, fileName: "README.md" }, project.id);
    await foreign.unlock();
    expect(foreign.bindings.setRewriteTarget).not.toHaveBeenCalled();
  });

  it("opens unsaved changes after editing is on, and turns editing off again if another project's file never opens", async () => {
    const same = unlockHarness({ kind: "draft", projectId: project.id, nodeId: 7, mode: "edit", displayName: "README.md" }, project.id);
    await same.unlock();
    expect(same.bindings.openNodeInTree).toHaveBeenCalledExactlyOnceWith(7, { projectId: project.id, mode: "edit" });
    expect(same.bindings.openNode).not.toHaveBeenCalled();

    const failed = unlockHarness({ kind: "draft", projectId: project.id, nodeId: 7, mode: "values", displayName: "package.json" }, other.id);
    failed.bindings.openNode.mockResolvedValueOnce(false);
    await failed.unlock();
    // Editing was on for the project being opened (set before the open was tried).
    expect(failed.bindings.setUnlockedChangeProjectId).toHaveBeenNthCalledWith(1, project.id);
    expect(failed.bindings.openNode).toHaveBeenCalledExactlyOnceWith(7, { projectId: project.id, mode: "values" });
    await Promise.resolve();
    await Promise.resolve();
    expect(failed.unlocked()).toBeNull();

    const opened = unlockHarness({ kind: "draft", projectId: project.id, nodeId: 7, mode: "edit", displayName: "README.md" }, other.id);
    await opened.unlock();
    await Promise.resolve();
    await Promise.resolve();
    expect(opened.unlocked()).toBe(project.id);
  });

  it("changing project turns editing off, except for the project editing was just turned on for", () => {
    const reset = body.statements.filter(ts.isExpressionStatement).map((statement) => statement.expression)
      .find((node): node is ts.CallExpression => ts.isCallExpression(node) && node.expression.getText(source) === "useEffect"
        && node.arguments[0]?.getText(source).includes("setUnlockedChangeProjectId((current)"));
    if (!reset) throw new Error("Missing project-change reset effect");
    let updater: ((current: number | null) => number | null) | undefined;
    const run = (selectedProjectId: number | null) => execute<() => void>(reset.arguments[0], {
      selectedProjectId,
      setUnlockedChangeProjectId: (value: typeof updater) => { updater = value; },
      setChangeUnlockTarget: vi.fn(), setChangeUnlockNext: vi.fn(), setRewriteTarget: vi.fn()
    })();
    run(9);
    expect(updater?.(4)).toBeNull();
    expect(updater?.(9)).toBe(9);
    expect(updater?.(null)).toBeNull();
    run(null);
    expect(updater?.(null)).toBeNull();
  });

  it("keeps the selected text when Suggest a change asks for editing first", () => {
    const requestChangeAccess = vi.fn();
    const setRewriteTarget = vi.fn();
    const openRewrite = callback<(target: unknown, name: string) => void>("openRewrite", {
      useCallback: (fn: unknown) => fn, connectorFrontendBuild: true, changesUnlocked: false, requestChangeAccess, setStatusText: vi.fn(), setRewriteTarget, setRewriteFileName: vi.fn()
    });
    openRewrite(target, "README.md");
    expect(requestChangeAccess).toHaveBeenCalledExactlyOnceWith({ kind: "rewrite", target, fileName: "README.md" });
    expect(setRewriteTarget).not.toHaveBeenCalled();
  });

  it("asks for editing before opening unsaved changes in a project where it is off", () => {
    const bindings = {
      useCallback: (fn: unknown) => fn, setDraftsVisible: vi.fn(), projects: [project, other], selectedProjectId: other.id,
      changesUnlocked: true, shellViewer: null, openNodeInTree: vi.fn(), setChangeUnlockNext: vi.fn(), setChangeUnlockTarget: vi.fn(),
      standaloneRef: { current: false }, closeStandaloneViewer: vi.fn(async () => true)
    };
    const open = callback<(draft: unknown, mode: string) => void>("openDraftForEditing", bindings);
    open({ projectId: project.id, nodeId: 7, displayName: "README.md" }, "edit");
    expect(bindings.openNodeInTree).not.toHaveBeenCalled();
    expect(bindings.setChangeUnlockTarget).toHaveBeenCalledExactlyOnceWith(project);
    expect(bindings.setChangeUnlockNext).toHaveBeenCalledExactlyOnceWith({ kind: "draft", projectId: project.id, nodeId: 7, mode: "edit", displayName: "README.md" });

    const unlocked = { ...bindings, selectedProjectId: project.id, openNodeInTree: vi.fn(), setChangeUnlockTarget: vi.fn() };
    callback<(draft: unknown, mode: string) => void>("openDraftForEditing", unlocked)({ projectId: project.id, nodeId: 7, displayName: "README.md" }, "values");
    expect(unlocked.openNodeInTree).toHaveBeenCalledExactlyOnceWith(7, { projectId: project.id, mode: "values" });
    expect(unlocked.setChangeUnlockTarget).not.toHaveBeenCalled();
  });

  it("treats a cancelled AI undo confirmation as nothing happening, not as a failure", async () => {
    const requireConnectorApi = vi.fn();
    const beginFileWrite = vi.fn();
    const undo = callback<(nodeId: number, sessionId: string, projectId?: number) => Promise<unknown>>("undoRewriteSession", {
      useCallback: (fn: unknown) => fn, connectorFrontendBuild: true, changesUnlocked: true, requestConfirm: vi.fn(async () => false),
      preview: null, selectedProjectId: project.id, beginFileWrite, requireConnectorApi, invalidatePreviewCache: vi.fn(), openNode: vi.fn(), setStatusText: vi.fn()
    });
    await expect(undo(7, "session-1", project.id)).resolves.toBeNull();
    expect(requireConnectorApi).not.toHaveBeenCalled();
    expect(beginFileWrite).not.toHaveBeenCalled();
    expect(appText).not.toContain("Undo cancelled. No file changed.");
    const history = readFileSync(new URL("../views/project-center/PreviousVersions.tsx", import.meta.url), "utf8") as string;
    expect(history).toContain("if (undone !== false) await load();");
    const rewrite = readFileSync(new URL("../views/RewriteDialog.tsx", import.meta.url), "utf8") as string;
    expect(rewrite).toContain("if (undone === false) {");
  });

  it("names what opens next in the dialog that turns editing on", () => {
    const html = renderToStaticMarkup(createElement(ChangeAccessDialog, { projectName: "Demo", nextStep: "Then Edit text opens for this file.", onCancel: vi.fn(), onUnlock: vi.fn() }));
    expect(html).toContain("Then Edit text opens for this file.");
    expect(html).toContain("Nothing changes until you review and save a change.");
  });
});

describe("read-only file tools while editing is off", () => {
  const preview: FilePreview = {
    nodeId: 7, projectId: 4, path: "C:/work/payments/README.md", displayPath: "README.md", displayName: "README.md",
    mode: "rendered", state: "ready", fileKind: "markdown", truncated: false, previewLimitBytes: 1000,
    wasRevealed: false, source: "# Hi\n", renderedHtml: "<h1>Hi</h1>", headings: [], links: []
  };
  const editor = { available: true, draft: null, saving: false, dirty: false, canUndo: false, onChange: vi.fn(), onSave: vi.fn(async () => true), onRevert: vi.fn(), onUndo: vi.fn() };

  it("offers the quick check under a document, and compare once the file has previous versions, with restoring and project tests behind editing", () => {
    const html = renderToStaticMarkup(createElement(PreviewPane, {
      preview, canReveal: false, onReveal: vi.fn(), onOpenProtectedSettings: vi.fn(), editor,
      onFileMutated: vi.fn(), setStatusText: vi.fn(), onRequestEditing: vi.fn()
    }));
    expect(html).toContain("reader-file-tools");
    // Check this file is always there, collapsed. Previous versions appears only
    // once the file has one (none are loaded in a static render).
    expect(html).toContain("Check this file");
    expect(html).toMatch(/class="correction-checks-toggle" type="button" aria-expanded="false"/);
    expect(html).not.toContain("Previous versions");
    const pane = readFileSync(new URL("../views/project-center/PreviewPane.tsx", import.meta.url), "utf8") as string;
    expect(pane).toContain("<PreviousVersions nodeId={preview.nodeId} saving={editor.saving} onFileMutated={onFileMutated} setStatusText={setStatusText} allowRestore={false}");
    expect(pane).toContain("allowRestore={false}");
    expect(pane).toContain("quickOnly");
    const history = readFileSync(new URL("../views/project-center/PreviousVersions.tsx", import.meta.url), "utf8") as string;
    expect(history).toContain("if (!allowRestore || saving || comparison?.restoreId !== snapshotId");
    expect(history).toContain("if (!allowRestore || saving || !onUndoAiSession");
    expect(history).toContain("{allowRestore ? (");
    const checks = readFileSync(new URL("../views/project-center/CorrectionChecks.tsx", import.meta.url), "utf8") as string;
    expect(checks).toContain("if (!quickOnly) void loadDefinitions();");
    expect(checks).toContain("{!quickOnly ? definitions.map(");
  });

  it("shows no file tools where this version of Code Hangar can't change files", () => {
    const html = renderToStaticMarkup(createElement(PreviewPane, {
      preview, canReveal: false, onReveal: vi.fn(), onOpenProtectedSettings: vi.fn(), editor: { ...editor, available: false },
      onFileMutated: vi.fn(), setStatusText: vi.fn()
    }));
    expect(html).not.toContain("reader-file-tools");
  });
});

describe("Suggest a change says where the text goes before it sends", () => {
  const config = (mode: AiProviderConfig["mode"], baseUrl = "https://api.example.test/v1"): AiProviderConfig => ({ mode, baseUrl, model: "m", format: "chat_completions" });

  it("names the destination for each provider mode", () => {
    expect(rewriteDestinationNote(config("local", "http://127.0.0.1:11434/v1"))).toBe("Sends your selected text and your instruction to the local AI model on your PC (127.0.0.1:11434). Stays on this PC.");
    expect(rewriteDestinationNote(config("api"))).toBe("Sends your selected text and your instruction to api.example.test over the internet.");
    expect(rewriteDestinationNote(config("codex"))).toContain("to Codex over the internet");
    expect(rewriteDestinationNote(config("off"))).toContain("nothing can be sent");
    expect(rewriteDestinationNote(null)).toContain("Settings › AI assistance");
  });

  it("marks the buttons that send without a separate preview", () => {
    const rewrite = readFileSync(new URL("../views/RewriteDialog.tsx", import.meta.url), "utf8") as string;
    expect(rewrite).toContain("Prepare suggestion (sends now)");
    expect(rewrite).toContain("Prepare again (sends now)");
    expect(rewrite).toContain("{rewriteDestinationNote(provider)}");
  });
});

describe("a file whose contents aren't shown says why, and offers only what can help", () => {
  const blocked = (blockedReason: string): FilePreview => ({
    nodeId: 3, projectId: 4, path: "C:/work/payments/.env", displayPath: ".env", displayName: ".env",
    mode: "rendered", state: "blocked", fileKind: "unsupported", truncated: false, previewLimitBytes: 1000,
    wasRevealed: false, source: null, renderedHtml: null, blockedReason, headings: [], links: []
  });
  const render = (reason: string, canReveal: boolean) => renderToStaticMarkup(createElement(PreviewPane, {
    preview: blocked(reason), canReveal, onReveal: vi.fn(), onOpenProtectedSettings: vi.fn()
  }));
  // The reasons crates/hangar-db gives for each kind of hidden file.
  const privateReason = "This file's contents are hidden to protect private data. To see it, choose \"Let me show individual files\" in Settings › Protected files.";
  const turnedOff = "Showing private files is turned off. To show one, choose \"Let me show individual files\" in Settings › Protected files.";
  const neverShown = "This file's contents are never shown, because Code Hangar always keeps this location hidden (for example, a .ssh folder).";
  const onlineOnly = "This file is online-only (not downloaded). Code Hangar won't download it to show it. To see it here, open it once in the app it belongs to.";
  const link = "Not shown because this file is a link. Code Hangar won't follow it to read the file it points to.";
  const parentLink = "Not shown because a parent folder is a link or junction. Code Hangar won't follow it to read files somewhere else.";

  it("reads the kind from the reason, and treats an unknown reason as a private file as before", () => {
    expect(hiddenContentsKind(privateReason)).toBe("private");
    expect(hiddenContentsKind(turnedOff)).toBe("private");
    expect(hiddenContentsKind(neverShown)).toBe("never");
    expect(hiddenContentsKind(onlineOnly)).toBe("online-only");
    expect(hiddenContentsKind(link)).toBe("link");
    expect(hiddenContentsKind(parentLink)).toBe("link");
    expect(hiddenContentsKind("Preview blocked by sensitive-file or Protected Zone policy.")).toBe("private");
    expect(hiddenContentsKind(null)).toBe("private");
  });

  it("offers Show contents or the Protected files link only for private files, without repeating the reason", () => {
    const showable = render(privateReason, true);
    expect(showable).toContain("Code Hangar doesn&#x27;t show this file&#x27;s contents");
    expect(showable).toContain(">Show contents</button>");
    expect(showable).not.toContain("Open Protected files");
    const settings = render(privateReason, false);
    expect(settings).toContain("Open Protected files");
    expect(settings).not.toContain(">Show contents</button>");
    expect(settings.match(/Let me show individual files/g)).toHaveLength(1);
    for (const reason of [neverShown, onlineOnly, link, parentLink]) {
      for (const canReveal of [true, false]) {
        const html = render(reason, canReveal);
        expect(html).toContain("Code Hangar doesn&#x27;t show this file&#x27;s contents");
        expect(html).not.toContain("Show contents");
        expect(html).not.toContain("Open Protected files");
        expect(html).not.toContain("hidden to protect private data");
      }
    }
  });
});

describe("with editing already on, the reading tools send you to Edit text", () => {
  it("names Edit text instead of asking to turn editing on again", () => {
    const restoreOn = renderToStaticMarkup(createElement(RestoreElsewhereHint, { editingOn: true, onRequestEditing: vi.fn() }));
    expect(restoreOn).toContain(">open Edit text</button>");
    expect(restoreOn).not.toContain("turn on editing");
    const testsOn = renderToStaticMarkup(createElement(ProjectTestsElsewhereHint, { editingOn: true, onRequestEditing: vi.fn() }));
    expect(testsOn).toContain(">Open Edit text</button>");
    expect(testsOn).not.toContain("Turn on editing");
    expect(testsOn).not.toContain("need editing to be on");
    expect(renderToStaticMarkup(createElement(RestoreElsewhereHint, { onRequestEditing: vi.fn() }))).toContain(">turn on editing</button>");
    expect(renderToStaticMarkup(createElement(ProjectTestsElsewhereHint, { onRequestEditing: vi.fn() }))).toContain(">Turn on editing</button>");
    const pane = readFileSync(new URL("../views/project-center/PreviewPane.tsx", import.meta.url), "utf8") as string;
    expect(pane.match(/editingOn=\{changeAuthorized\}/g)).toHaveLength(2);
    const center = readFileSync(new URL("../views/ProjectCenterView.tsx", import.meta.url), "utf8") as string;
    expect(center).toContain("onRequestEditing={() => (changesUnlocked ? setPreviewMode(\"edit\") : onRequestChangeAccess(\"edit\"))}");
  });

  it("opens the mode without a second confirmation when editing is already on", () => {
    const bindings = {
      useCallback: (fn: unknown) => fn, shellViewer: null, selectedProject: project, changesUnlocked: true,
      setStatusText: vi.fn(), setPreviewMode: vi.fn(), setChangeUnlockNext: vi.fn(), setChangeUnlockTarget: vi.fn()
    };
    callback<(next?: unknown) => void>("requestChangeAccess", bindings)({ kind: "mode", mode: "edit" });
    expect(bindings.setPreviewMode).toHaveBeenCalledExactlyOnceWith("edit");
    expect(bindings.setChangeUnlockTarget).not.toHaveBeenCalled();
    expect(bindings.setChangeUnlockNext).not.toHaveBeenCalled();

    const off = { ...bindings, changesUnlocked: false, setPreviewMode: vi.fn(), setChangeUnlockNext: vi.fn(), setChangeUnlockTarget: vi.fn() };
    callback<(next?: unknown) => void>("requestChangeAccess", off)({ kind: "mode", mode: "values" });
    expect(off.setPreviewMode).not.toHaveBeenCalled();
    expect(off.setChangeUnlockTarget).toHaveBeenCalledExactlyOnceWith(project);
    expect(off.setChangeUnlockNext).toHaveBeenCalledExactlyOnceWith({ kind: "mode", mode: "values" });
  });
});
