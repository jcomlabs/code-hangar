// Adversarial round on the Viewer: a folder outside your projects can hold one
// of them, Undo must not drop unsaved typing, and a check that fails never
// leaves a file "checking" for ever.
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import { INITIAL_VIEWER_STATE, viewerDirtyCount, viewerUnkeptCount, viewerReducer, type ViewerAction, type ViewerState } from "../standalone/standaloneSession";
import type { StandaloneDocument } from "../standalone/standaloneTypes";
import type { StandaloneSessionHandle } from "../standalone/useStandaloneSession";
import type { FilePreview } from "../types";
import StandaloneDocumentView, { VIEWER_COPY, VIEWER_EDIT_REASONS, viewerEditReason } from "../views/StandaloneDocumentView";

const PATH = "C:\\Code\\ProjA\\README.md";
const KEY = "c:/code/proja/readme.md";

function preview(overrides: Partial<FilePreview> = {}): FilePreview {
  return {
    nodeId: -1, projectId: -1, path: PATH, displayPath: PATH, displayName: "README.md",
    mode: "source", state: "ready", fileKind: "markdown", truncated: false, previewLimitBytes: 1_048_576, wasRevealed: false,
    source: "# Read me\n", renderedHtml: "<h1>Read me</h1>", headings: [], links: [], sizeBytes: 10,
    ...overrides
  };
}

function doc(overrides: Partial<StandaloneDocument> = {}): StandaloneDocument {
  return {
    inputPath: PATH, folder: "C:\\Code\\ProjA", preview: preview(), contentHash: "hash-1",
    facts: { encoding: "utf-8", sizeBytes: 10, readOnlyAttribute: false, otherNames: 0 }, editable: true, notEditableReason: null,
    interruptedSave: null, ...overrides
  };
}

function handle(actions: ViewerAction[]): StandaloneSessionHandle {
  const state: ViewerState = actions.reduce(viewerReducer, INITIAL_VIEWER_STATE);
  return {
    session: state.session,
    dirtyCount: viewerDirtyCount(state),
    unkeptCount: viewerUnkeptCount(state),
    dispatch: vi.fn(),
    openFromWindows: vi.fn(),
    openFolderFromWindows: vi.fn(),
    openFile: vi.fn(),
    markResolved: vi.fn(),
    markListUnavailable: vi.fn(),
    markCheckFailed: vi.fn(),
    handOff: vi.fn(() => null),
    isOpenInViewer: vi.fn(() => false),
    hasUnsavedChanges: vi.fn(() => false),
    expand: vi.fn(),
    exit: vi.fn(),
    stateRef: { current: state }
  };
}

function decode(html: string): string {
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}

function render(viewer: StandaloneSessionHandle, onOpenInProject?: (path: string) => void, initialStoredDrafts?: Record<string, null>) {
  return decode(renderToStaticMarkup(createElement(StandaloneDocumentView, {
    viewer,
    mutationAvailable: true,
    requestConfirm: vi.fn(async () => true),
    setStatusText: vi.fn(),
    onExit: vi.fn(),
    onOpenAnotherFile: vi.fn(),
    onAddFolderToProjects: vi.fn(),
    onOpenInProject,
    initialStoredDrafts
  })));
}

function buttonWith(html: string, text: string): string | null {
  return html.match(new RegExp(`<button[^>]*>(?:(?!</button>).)*${text}(?:(?!</button>).)*</button>`))?.[0] ?? null;
}

const opened: ViewerAction[] = [
  { type: "openFolder", root: "C:\\Code", seq: 1 },
  { type: "openFile", path: PATH, placeRoot: "C:\\Code", placeKind: "folder", resolved: false },
  { type: "docLoading", key: KEY, seq: 1 },
  { type: "docLoaded", key: KEY, seq: 1, doc: doc() }
];

describe("a file in a project, reached from a Viewer folder (adversarial #1, #6)", () => {
  it("never claims it is outside your projects and keeps Edit off with the project's name", () => {
    const html = render(handle([...opened, { type: "inProject", path: PATH, projectRoot: "C:\\Code\\ProjA" }]), vi.fn());
    expect(html).toContain(VIEWER_COPY.inProject("README.md", "ProjA"));
    expect(html).not.toContain("It isn't in your projects");
    const edit = buttonWith(html, "Edit text")!;
    expect(edit).toContain("disabled");
    expect(edit).toContain(VIEWER_EDIT_REASONS.inProject("ProjA"));
    expect(buttonWith(html, "Open in its project")).toContain(VIEWER_COPY.openInProjectHelp);
    expect(buttonWith(html, "Add its folder to my projects")).toContain("disabled");
  });

  it("stays in 'checking' with Edit off until the check answers", () => {
    const html = render(handle(opened));
    expect(html).toContain(VIEWER_COPY.checking("README.md"));
    expect(buttonWith(html, "Edit text")).toContain(VIEWER_EDIT_REASONS.checking);
  });

  it("the project reason wins over every other reason", () => {
    const base = { mutationAvailable: true, resolved: true, listUnavailable: false, doc: doc() };
    expect(viewerEditReason({ ...base, projectRoot: "C:\\Code\\ProjA" })).toBe(VIEWER_EDIT_REASONS.inProject("ProjA"));
    expect(viewerEditReason({ ...base, resolved: false, checkFailed: true })).toBe(VIEWER_EDIT_REASONS.checkFailed);
    expect(viewerEditReason(base)).toBeNull();
  });
});

describe("a check that didn't finish (adversarial #8)", () => {
  it("says so instead of 'checking', and keeps Edit off", () => {
    const html = render(handle([...opened, { type: "checkFailed", path: PATH }]));
    expect(html).toContain(VIEWER_COPY.checkFailed("README.md"));
    expect(html).not.toContain(VIEWER_COPY.checking("README.md"));
    expect(buttonWith(html, "Edit text")).toContain(VIEWER_EDIT_REASONS.checkFailed);
  });
});

describe("Undo last change and unsaved typing (adversarial #2)", () => {
  const editing: ViewerAction[] = [
    { type: "openFile", path: "C:\\notes\\todo.md", resolved: true, seq: 1, mode: "edit" },
    { type: "docLoading", key: "c:/notes/todo.md", seq: 1 },
    { type: "docLoaded", key: "c:/notes/todo.md", seq: 1, doc: doc({ inputPath: "C:\\notes\\todo.md", preview: preview({ path: "C:\\notes\\todo.md", displayName: "todo.md" }) }) },
    { type: "editOn", key: "c:/notes/todo.md" },
    { type: "draftStart", key: "c:/notes/todo.md", baseline: "# Read me\n", baselineHash: "hash-1" },
    { type: "draftChange", key: "c:/notes/todo.md", text: "# Read me\nSaved line\n" },
    { type: "saved", key: "c:/notes/todo.md", content: "# Read me\nSaved line\n", afterHash: "hash-2", oldCopyHash: "hash-1", oldCopyName: "todo.old.md" }
  ];

  it("offers Undo last change right after a save", () => {
    // After a save the file's kept draft has been read (CH-P1-09).
    const html = render(handle(editing), undefined, { "c:/notes/todo.md": null });
    expect(buttonWith(html, "Undo last change")).not.toBeNull();
  });

  it("hides it once more text is typed, so the typing can't be dropped", () => {
    const html = render(handle([...editing, { type: "draftChange", key: "c:/notes/todo.md", text: "# Read me\nSaved line\nTyped after\n" }]));
    expect(buttonWith(html, "Undo last change")).toBeNull();
  });

  it("both put-back paths refuse while text is unsaved", () => {
    const source = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8") as string;
    const undo = source.slice(source.indexOf("const undoLastSave"), source.indexOf("const discardDraft"));
    expect(undo.indexOf("viewerDraftDirty(draft)")).toBeGreaterThan(-1);
    expect(undo.indexOf("viewerDraftDirty(draft)")).toBeLessThan(undo.indexOf("api.oldCopyRestore"));
    const putBack = source.slice(source.indexOf("const putBackInterrupted"), source.indexOf("const keepInterrupted"));
    expect(putBack.indexOf("viewerDraftDirty(draft)")).toBeGreaterThan(-1);
    expect(putBack.indexOf("viewerDraftDirty(draft)")).toBeLessThan(putBack.indexOf("api.oldCopyRestore"));
    expect(putBack.indexOf("viewerDraftDirty(draft)")).toBeLessThan(putBack.indexOf("api.versionRestore"));
    expect(source).toContain("canUndo: viewerUndoAvailable(lastSaved, draft)");
  });
});

describe("App wiring (adversarial #1, #3, #8)", () => {
  const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
  const hook = readFileSync(new URL("../standalone/useStandaloneSession.ts", import.meta.url), "utf8") as string;

  it("every file reached from inside Viewer is checked against your projects", () => {
    expect(hook).not.toMatch(/placeKind: "folder", resolved: true/);
    expect(hook).not.toContain("already known to be outside your projects");
    expect(hook).toContain("void runViewerPathCheck(path, checkPathRef.current, dispatch)");
    expect(hook).toContain("void runViewerPathCheck(starting.path, checkPathRef.current, dispatch)");
    expect(app).toContain("viewerCheckPathRef.current = async (path) => {");
    expect(app).toContain("onOpenInProject={(path) => enqueueOpenRequests([path])}");
  });

  it("asks before a hand-off drops unsaved Viewer changes", () => {
    const ask = app.indexOf("const unsavedInViewer = viewerHasUnsavedChanges(path)");
    const handOff = app.indexOf("const viewerMode = handOffFromViewer(path, { discardChanges: unsavedInViewer })");
    expect(ask).toBeGreaterThan(-1);
    expect(handOff).toBeGreaterThan(ask);
    expect(app.slice(ask, handOff)).toContain("requestConfirm(viewerHandOffQuestion(");
    expect(app.slice(ask, handOff)).toContain("setStatusText(viewerHandOffKept(");
  });

  it("a failed reconcile ends the 'checking' state of the file it was checking", () => {
    expect(app).toContain("if (directFileOpen || isOpenInViewer(path)) markViewerCheckFailed(path);");
  });
});
