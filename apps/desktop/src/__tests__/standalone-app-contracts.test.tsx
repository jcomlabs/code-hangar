// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { globalPaletteShortcut } from "../commandPalette";

import { VIEWER_CLOSED_STATUS, VIEWER_DRAFTS_BLOCK_PROJECT_DRAFT, viewerExitQuestion } from "../standalone/standaloneRouting";
import { INITIAL_VIEWER_STATE, viewerReducer } from "../standalone/standaloneSession";
import type { FilePreview } from "../types";
import { ChangeReviewDialog } from "../views/project-center/ChangeReviewDialog";
import { OUTSIDE_PROJECTS_PRIVATE_REASON, PreviewPane, hiddenContentsKind } from "../views/project-center/PreviewPane";

// Execute the real App handlers, as editing-continues-after-unlock does.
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

function callback<T>(name: string, bindings: Record<string, unknown>): T {
  const variable = body.statements.filter(ts.isVariableStatement).flatMap((statement) => [...statement.declarationList.declarations])
    .find((item) => ts.isIdentifier(item.name) && item.name.text === name);
  const call = variable?.initializer;
  if (!call || !ts.isCallExpression(call)) throw new Error(`Missing ${name}`);
  const { outputText } = ts.transpileModule(`const selected = (${call.arguments[0].getText(source)});`, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext, jsx: ts.JsxEmit.React } });
  return new Function(...Object.keys(bindings), `${outputText}\nreturn selected;`)(...Object.values(bindings)) as T;
}

function between(start: string, end: string): string {
  const s = appText.indexOf(start);
  const e = appText.indexOf(end, s + start.length);
  expect(s, start).toBeGreaterThanOrEqual(0);
  expect(e, end).toBeGreaterThan(s);
  return appText.slice(s, e);
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

const shortcutListenerSource = appText.slice(
  appText.lastIndexOf("const onKeyDown =", appText.indexOf("const paletteShortcut = globalPaletteShortcut(")),
  appText.indexOf('window.addEventListener("keydown", onKeyDown)', appText.indexOf("const paletteShortcut = globalPaletteShortcut("))
);
const shortcutListener = ts.transpileModule(shortcutListenerSource, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 }
}).outputText;

describe("workspace shortcuts while a guide or Viewer is open", () => {
  function keyboard() {
    const activeApplicationDialog = vi.fn<() => object | null>(() => null);
    const standaloneRef = { current: false };
    const bindings = {
      activeApplicationDialog, standaloneRef, globalPaletteShortcut, paletteShortcutBlocked: false,
      contextMenu: null, isEditableTarget: () => false, openQuickOpen: vi.fn(), openCommandPalette: vi.fn(),
      goBack: vi.fn(), goForward: vi.fn()
    };
    const handle = new Function(...Object.keys(bindings), shortcutListener + "\nreturn onKeyDown;")(...Object.values(bindings));
    function press(key: string, modifiers: { ctrlKey?: boolean; altKey?: boolean; defaultPrevented?: boolean }) {
      const preventDefault = vi.fn();
      handle({ key, preventDefault, ...modifiers });
      return preventDefault;
    }
    return { ...bindings, press };
  }

  it("leaves guide reading modal, then restores the palette and history in practice mode", () => {
    const keys = keyboard();
    keys.activeApplicationDialog.mockReturnValue({});
    expect(keys.press("k", { ctrlKey: true })).toHaveBeenCalled();
    keys.press("p", { ctrlKey: true });
    keys.press("ArrowLeft", { altKey: true });
    expect(keys.openCommandPalette).not.toHaveBeenCalled();
    expect(keys.openQuickOpen).not.toHaveBeenCalled();
    expect(keys.goBack).not.toHaveBeenCalled();
    keys.activeApplicationDialog.mockReturnValue(null);
    keys.press("k", { ctrlKey: true });
    keys.press("ArrowLeft", { altKey: true });
    expect(keys.openCommandPalette).toHaveBeenCalledOnce();
    expect(keys.goBack).toHaveBeenCalledOnce();
  });

  it("keeps Viewer shortcuts disabled and respects a key already handled by a child", () => {
    const keys = keyboard();
    keys.standaloneRef.current = true;
    expect(keys.press("p", { ctrlKey: true })).toHaveBeenCalled();
    expect(keys.press("ArrowRight", { altKey: true })).toHaveBeenCalled();
    keys.standaloneRef.current = false;
    keys.press("p", { ctrlKey: true, defaultPrevented: true });
    expect(keys.openQuickOpen).not.toHaveBeenCalled();
    expect(keys.goForward).not.toHaveBeenCalled();
  });
});

describe("closing Viewer", () => {
  function closeHarness(dirty: number, answer: boolean) {
    const bindings = {
      useCallback: (fn: unknown) => fn, viewerUnkeptCount: dirty,
      viewerUnkeptNames: Array.from({ length: dirty }, (_, index) => `note${index + 1}.md`), requestConfirm: vi.fn(async () => answer), setStatusText: vi.fn(), exitViewer: vi.fn(),
      viewerExitQuestion, VIEWER_CLOSED_STATUS
    };
    return { bindings, close: callback<(options?: { blockedMessage?: string; closedMessage?: string | null }) => Promise<boolean>>("closeStandaloneViewer", bindings) };
  }

  it("closes at once without unsaved changes and says nothing was added", async () => {
    const { bindings, close } = closeHarness(0, true);
    expect(await close()).toBe(true);
    expect(bindings.requestConfirm).not.toHaveBeenCalled();
    expect(bindings.exitViewer).toHaveBeenCalledOnce();
    expect(bindings.setStatusText).toHaveBeenCalledExactlyOnceWith("Viewer closed. Nothing was added to your projects.");
  });

  it("asks before discarding unsaved Viewer changes, and keeps them when the person says no", async () => {
    const kept = closeHarness(2, false);
    expect(await kept.close({ blockedMessage: VIEWER_DRAFTS_BLOCK_PROJECT_DRAFT })).toBe(false);
    // The question names the files, like closing one tab does.
    expect(kept.bindings.requestConfirm).toHaveBeenCalledWith(viewerExitQuestion(2, ["note1.md", "note2.md"]), expect.objectContaining({ confirmLabel: "Discard and close", cancelLabel: "Keep editing" }));
    expect(kept.bindings.exitViewer).not.toHaveBeenCalled();
    expect(kept.bindings.setStatusText).toHaveBeenCalledExactlyOnceWith(VIEWER_DRAFTS_BLOCK_PROJECT_DRAFT);
    const discarded = closeHarness(2, true);
    expect(await discarded.close({ closedMessage: null })).toBe(true);
    expect(discarded.bindings.exitViewer).toHaveBeenCalledOnce();
    expect(discarded.bindings.setStatusText).not.toHaveBeenCalled();
  });
});

describe("opening a project draft while Viewer is open (#26)", () => {
  const project = { id: 4, name: "Payments API", path: "C:/work/payments" };
  function draftHarness(viewerOpen: boolean, closes: boolean) {
    return {
      useCallback: (fn: unknown) => fn, setDraftsVisible: vi.fn(), projects: [project], selectedProjectId: project.id,
      changesUnlocked: true, shellViewer: null, openNodeInTree: vi.fn(), setChangeUnlockNext: vi.fn(), setChangeUnlockTarget: vi.fn(),
      standaloneRef: { current: viewerOpen }, closeStandaloneViewer: vi.fn(async () => closes), VIEWER_DRAFTS_BLOCK_PROJECT_DRAFT
    };
  }

  it("closes Viewer first, then opens the draft", async () => {
    const bindings = draftHarness(true, true);
    callback<(draft: unknown, mode: string) => void>("openDraftForEditing", bindings)({ projectId: project.id, nodeId: 7, displayName: "README.md" }, "edit");
    expect(bindings.openNodeInTree).not.toHaveBeenCalled();
    expect(bindings.closeStandaloneViewer).toHaveBeenCalledExactlyOnceWith({ blockedMessage: VIEWER_DRAFTS_BLOCK_PROJECT_DRAFT, closedMessage: null });
    await flush();
    expect(bindings.openNodeInTree).toHaveBeenCalledExactlyOnceWith(7, { projectId: project.id, mode: "edit" });
  });

  it("opens nothing while Viewer keeps its unsaved changes", async () => {
    const bindings = draftHarness(true, false);
    callback<(draft: unknown, mode: string) => void>("openDraftForEditing", bindings)({ projectId: project.id, nodeId: 7, displayName: "README.md" }, "edit");
    await flush();
    expect(bindings.openNodeInTree).not.toHaveBeenCalled();
    expect(bindings.setChangeUnlockTarget).not.toHaveBeenCalled();
  });

  it("opens straight away when Viewer isn't open", () => {
    const bindings = draftHarness(false, true);
    callback<(draft: unknown, mode: string) => void>("openDraftForEditing", bindings)({ projectId: project.id, nodeId: 7, displayName: "README.md" }, "values");
    expect(bindings.closeStandaloneViewer).not.toHaveBeenCalled();
    expect(bindings.openNodeInTree).toHaveBeenCalledExactlyOnceWith(7, { projectId: project.id, mode: "values" });
  });
});

describe("in-app picks go through the Windows lane", () => {
  it("queues the path, supersedes older requests and wakes the drain", () => {
    const queue = { current: [] as string[] };
    const latest = { current: 3 };
    const bindings = {
      useCallback: (fn: unknown) => fn, inAppOpenQueueRef: queue, shellOpenLatestRequestSequenceRef: latest,
      shellOpenRequestSequenceRef: { current: 5 }, invalidateShellOpenIntent: vi.fn(), shellOpenProcessingRef: { current: true },
      shellOpenRerunRef: { current: false }, setShellOpenRevision: vi.fn()
    };
    callback<(paths: string[]) => void>("enqueueOpenRequests", bindings)(["C:\\notes\\todo.md"]);
    expect(queue.current).toEqual(["C:\\notes\\todo.md"]);
    expect(latest.current).toBe(6);
    expect(bindings.invalidateShellOpenIntent).toHaveBeenCalledOnce();
    expect(bindings.shellOpenRerunRef.current).toBe(true);
    expect(bindings.setShellOpenRevision).toHaveBeenCalledOnce();
    callback<(paths: string[]) => void>("enqueueOpenRequests", bindings)([]);
    expect(bindings.setShellOpenRevision).toHaveBeenCalledOnce();
  });

  it("offers Open a file in Viewer… and Open a folder in Viewer… in the command palette", () => {
    const palette = between("const paletteCommands = useMemo<PaletteCommand[]>(() => {", "const continueSubtreeScan = useCallback");
    expect(palette).toContain('label: "Open a file in Viewer…"');
    expect(palette).toContain("run: go(() => void openFileInViewerPicker())");
    expect(palette).toContain('label: "Open a folder in Viewer…"');
    expect(palette).toContain("run: go(() => void openFolderInViewerPicker())");
    const folderPick = between("const openFolderInViewerPicker = useCallback", "const previewShellOpenPath = useCallback");
    // A folder inside one of your projects opens there, not in Viewer.
    expect(folderPick.indexOf("if (inspection.knownProjectRoot)")).toBeLessThan(folderPick.indexOf("openFolderInViewer(inspection.inputPath)"));
  });
});

describe("Viewer in the App shell", () => {
  it("replaces the workspace while open and hides it without changing it", () => {
    const viewerIndex = appText.indexOf("{standalone.session ? (\n        <Suspense");
    const gridIndex = appText.indexOf("<WorkspaceGrid mode=");
    expect(viewerIndex).toBeGreaterThanOrEqual(0);
    expect(viewerIndex).toBeLessThan(gridIndex);
    expect(appText).toContain('style={standalone.session ? { ...workspaceStyle, display: "none" } : workspaceStyle}');
  });

  it("turns off the top bar and its shortcuts while Viewer is open", () => {
    expect(appText).toContain("const viewerActive = shellViewer !== null || standalone.session !== null;");
    expect(appText).not.toContain("disabled={shellViewer !== null");
    expect(appText.match(/disabled=\{viewerActive/g)?.length).toBe(8);
  });

  it("counts unsaved Viewer changes not yet kept as a draft in the close guard and the reload guard", () => {
    expect(appText).toContain("draftCount: unsavedDraftCount + viewerUnkeptCount,");
    expect(appText).not.toContain("viewerDirtyCount");
    const unload = between("if (unsavedDraftCount + viewerUnkeptCount === 0) return;", "const invalidatePreviewCache = useCallback");
    expect(unload).toContain("}, [unsavedDraftCount, viewerUnkeptCount]);");
  });

  it("offers Edit text only for UTF-8, and explains a wait instead of hiding the button (#27, #28)", () => {
    const editor = between("editor={{\n              available: mutationAvailable && nativeClose.ready", "togglePin={togglePin}");
    expect(editor).toContain("&& textEncodingEditable(preview)");
    expect(editor).toContain("projectEditPendingReason(selectedProjectScanRoot?.enabled === false)");
    expect(editor).toContain("encodingEditReason(");
    expect(appText).toContain("|| preview.nodeId <= 0 || preview.truncated || preview.wasRevealed || !textEncodingEditable(preview)) return;");
  });

  function addFolderHarness(rootsAdd: (folder: string) => Promise<{ id: number; path: string }>) {
    const folder = "C:\\fixture\\notes";
    const first = viewerReducer(INITIAL_VIEWER_STATE, { type: "openFile", path: folder + "\\one.md", resolved: true });
    const viewerStateRef = { current: viewerReducer(first, { type: "openFile", path: folder + "\\two.md", resolved: true }) };
    const bindings = {
      viewerStateRef, shellOpenIntentGenerationRef: { current: 0 },
      exitViewer: () => { viewerStateRef.current = viewerReducer(viewerStateRef.current, { type: "exit" }); },
      api: { rootsAdd, projectsListLite: async () => [{ id: 13, scanRootId: 7 }] },
      displayLocalPath: (path: string) => path, backendErrorLine: (e: Error) => e.message,
      setStatusText: vi.fn(), markSessionInventoryNeedsRefresh: vi.fn(), setRoots: vi.fn(),
      startInventoryForRoots: vi.fn(), projectListOrderRef: { current: { issue: () => 1, accept: () => true } },
      setProjects: vi.fn(), setProjectsFromCache: vi.fn(), selectProject: vi.fn(), showMoment: vi.fn(), refreshSideData: vi.fn()
    };
    return { ...bindings, add: callback<(folder: string, fromViewer?: boolean) => Promise<boolean>>("addViewerFolderToProjects", bindings), folder };
  }

  it("keeps both Viewer tabs and the selected document when adding their folder fails, then allows a retry", async () => {
    const rootsAdd = vi.fn<(folder: string) => Promise<{ id: number; path: string }>>()
      .mockRejectedValueOnce(new Error("Folder unavailable"))
      .mockImplementation(async (path) => ({ id: 7, path }));
    const h = addFolderHarness(rootsAdd);
    const before = h.viewerStateRef.current;
    await h.add(h.folder, true);
    expect(h.viewerStateRef.current).toBe(before);
    expect(h.setStatusText).toHaveBeenCalledWith("Folder unavailable");
    expect(h.startInventoryForRoots).not.toHaveBeenCalled();
    await h.add(h.folder, true);
    expect(h.viewerStateRef.current.session).toBeNull();
    expect(h.startInventoryForRoots).toHaveBeenCalledExactlyOnceWith([7]);
    expect(h.selectProject).toHaveBeenCalledExactlyOnceWith(13);
  });

  it("keeps a draft started while the folder was being added", async () => {
    let accept!: (root: { id: number; path: string }) => void;
    const h = addFolderHarness(() => new Promise((resolve) => { accept = resolve; }));
    const adding = h.add(h.folder, true);
    const key = "c:/fixture/notes/two.md";
    h.viewerStateRef.current = viewerReducer(h.viewerStateRef.current, { type: "draftStart", key, baseline: "original", baselineHash: "hash-two" });
    h.viewerStateRef.current = viewerReducer(h.viewerStateRef.current, { type: "draftChange", key, text: "new notes" });
    accept({ id: 7, path: h.folder });
    await adding;
    expect(h.viewerStateRef.current.session?.drafts[key]?.text).toBe("new notes");
    expect(h.startInventoryForRoots).toHaveBeenCalledExactlyOnceWith([7]);
    expect(h.selectProject).not.toHaveBeenCalled();
  });

  it("leaves a newly selected project open when registration finishes later", async () => {
    let accept!: (root: { id: number; path: string }) => void;
    const h = addFolderHarness(() => new Promise((resolve) => { accept = resolve; }));
    h.exitViewer();
    const adding = h.add(h.folder);
    h.shellOpenIntentGenerationRef.current++;
    accept({ id: 7, path: h.folder });
    expect(await adding).toBe(true);
    expect(h.selectProject).not.toHaveBeenCalled();
    expect(h.startInventoryForRoots).toHaveBeenCalledExactlyOnceWith([7]);
    expect(h.showMoment).toHaveBeenCalledWith(expect.objectContaining({ action: expect.objectContaining({ label: "Open its files" }) }));
  });

  it("keeps an unrelated Viewer session open when registering from the workspace", async () => {
    const h = addFolderHarness(async (path) => ({ id: 7, path }));
    const original = h.viewerStateRef.current;
    expect(await h.add(h.folder)).toBe(true);
    expect(h.viewerStateRef.current).toBe(original);
    expect(h.selectProject).not.toHaveBeenCalled();
  });
});

function preview(overrides: Partial<FilePreview> = {}): FilePreview {
  return {
    nodeId: -1, projectId: -1, path: "C:\\notes\\todo.md", displayPath: "C:\\notes\\todo.md", displayName: "todo.md",
    mode: "source", state: "ready", fileKind: "markdown", truncated: false, previewLimitBytes: 1024, wasRevealed: false,
    source: "# Todo\n", renderedHtml: "<h1>Todo</h1>", headings: [], links: [], ...overrides
  };
}

describe("PreviewPane in Viewer", () => {
  it("reviews through the Viewer's own review, not the project file's", () => {
    const pane = readFileSync(new URL("../views/project-center/PreviewPane.tsx", import.meta.url), "utf8") as string;
    const review = pane.slice(pane.indexOf("async function reviewDraft()"), pane.indexOf("async function applyReviewed()"));
    expect(review.indexOf("editor.review\n")).toBeGreaterThanOrEqual(0);
    expect(review.indexOf("await editor.review(editor.draft, baseline)")).toBeLessThan(review.indexOf("await api.fileEditPreview(preview.nodeId, editor.draft, baseline)"));
  });

  it("shows the saved note with Undo, and no What changed link, in Viewer", () => {
    const html = renderToStaticMarkup(createElement(PreviewPane, {
      preview: preview(), onReveal: vi.fn(), canReveal: false, onOpenProtectedSettings: vi.fn(), editing: true,
      editor: {
        available: true, draft: "# Todo\n", baseline: "# Todo\n", saving: false, dirty: false, canUndo: true,
        onChange: vi.fn(), onSave: vi.fn(async () => true), onRevert: vi.fn(), onUndo: vi.fn(),
        review: vi.fn(), savedNotice: "Saved. The text from before is kept, so you can undo."
      }
    }));
    expect(html).toContain("Saved. The text from before is kept, so you can undo.");
    expect(html).toContain("Undo last change");
    expect(html).not.toContain("See it in What changed");
  });

  it("recognises the outside-your-projects reason and never offers to show the file", () => {
    expect(hiddenContentsKind(OUTSIDE_PROJECTS_PRIVATE_REASON)).toBe("outside-projects");
    const blocked = renderToStaticMarkup(createElement(PreviewPane, {
      preview: preview({ state: "blocked", source: null, renderedHtml: null, blockedReason: OUTSIDE_PROJECTS_PRIVATE_REASON }),
      onReveal: vi.fn(), canReveal: true, onOpenProtectedSettings: vi.fn()
    }));
    expect(blocked).not.toContain("Show contents");
    expect(blocked).not.toContain("Open Protected files");
  });

  it("notes a file that isn't plain UTF-8 while reading it", () => {
    const html = renderToStaticMarkup(createElement(PreviewPane, {
      preview: { ...preview(), textEncoding: "utf-16le" } as FilePreview, onReveal: vi.fn(), canReveal: false, onOpenProtectedSettings: vi.fn()
    }));
    expect(html).toContain("This file is saved as UTF-16 text.");
  });

  it("treats Git not checked as neutral in the change review", () => {
    const html = renderToStaticMarkup(createElement(ChangeReviewDialog, {
      preview: {
        nodeId: -1, projectId: -1, beforeHash: "a", afterHash: "b", addedLines: 1, removedLines: 0, hunks: [], diffTruncated: false,
        validation: { status: "passed", label: "Checks passed", note: "" },
        gitContext: { state: "not_checked", label: "Git not checked", note: "Code Hangar doesn't look at Git for files outside your projects.", otherChangedFiles: 0 }
      },
      fileName: "todo.md", onClose: vi.fn(), onApply: vi.fn()
    }));
    expect(html).toContain("git-not_checked");
    expect(html).not.toContain("git-not_checked warning");
  });
});

describe("a draft never starts from text that can't be saved (#27)", () => {
  it("seeds a draft only for UTF-8 text", () => {
    const seed = body.statements.filter(ts.isExpressionStatement).map((statement) => statement.expression)
      .find((node): node is ts.CallExpression => ts.isCallExpression(node) && node.expression.getText(source) === "useEffect" && node.arguments[0]?.getText(source).includes('dispatchFileDraft({ type: "open"'));
    if (!seed) throw new Error("Missing the draft-seeding effect");
    const run = (textEncoding: string) => {
      const dispatchFileDraft = vi.fn();
      const { outputText } = ts.transpileModule(`const selected = (${seed.arguments[0].getText(source)});`, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext } });
      const bindings = {
        previewMode: "edit", projects: [], dispatchFileDraft, textEncodingEditable: (value: { state: string; textEncoding?: string }) => value.state === "ready" && (value.textEncoding == null || value.textEncoding.startsWith("utf-8")),
        preview: { ...preview({ nodeId: 12, projectId: 4, source: "Configuração" }), textEncoding }
      };
      (new Function(...Object.keys(bindings), `${outputText}\nreturn selected;`)(...Object.values(bindings)) as () => void)();
      return dispatchFileDraft;
    };
    expect(run("utf-8")).toHaveBeenCalledOnce();
    expect(run("utf-8-bom")).toHaveBeenCalledOnce();
    expect(run("windows-1252")).not.toHaveBeenCalled();
    expect(run("utf-16le")).not.toHaveBeenCalled();
  });
});

describe("project file not yet in the list (#28)", () => {
  it("shows a disabled Edit text with the reason", () => {
    const center = readFileSync(new URL("../views/ProjectCenterView.tsx", import.meta.url), "utf8") as string;
    expect(center).toContain("{!editor.available && editor.pendingReason ? (");
    expect(center).toContain('disabled aria-label="Edit text (not available yet)" data-help={editor.pendingReason}');
  });
});
