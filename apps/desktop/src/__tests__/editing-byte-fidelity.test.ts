// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { dispatchFileDraft, getFileDraftSnapshot } from "../fileDraftStore";
import { mixedLineEndingChange } from "../draftEditing";
import { countLineEndings } from "../fileDrafts";
import { beginFileWrite, fileNameForWrite, hasPendingFileWrites, setEditCloseReady, setEditClosing } from "../editLifecycle";
import { createEditingFixtureApi } from "../editingFixtures";
import { completeValueDraftApply, discardAllValueDrafts, getValueDraftSnapshot, reconcileValueDrafts, setValueDraft } from "../valueDrafts";
import { LineEndingChangeNotice } from "../views/project-center/PreviewPane";
import { textEncodingEditable } from "../standalone/textEncoding";
import type { EditableValue, EditableValueSet, FileEditPreview, FilePreview, ValueEditRequest } from "../types";

// Select and execute the real handlers, not a rewritten version of their logic.
// The receiving API is the explicitly synthetic, in-memory editing engine.
function component(file: string, name: string) {
  const source = ts.createSourceFile(file, readFileSync(new URL(file, import.meta.url), "utf8"), ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
  let body: ts.Block | undefined;
  const visit = (node: ts.Node) => {
    if ((ts.isFunctionDeclaration(node) || ts.isFunctionExpression(node)) && node.name?.text === name) body = node.body;
    ts.forEachChild(node, visit);
  };
  visit(source);
  if (!body) throw new Error(`Missing ${name}`);
  const block = body;
  function execute<T>(node: ts.Node, bindings: Record<string, unknown>): T {
    const { outputText } = ts.transpileModule(`const selected = (${node.getText(source)});`, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext } });
    return new Function(...Object.keys(bindings), `${outputText}\nreturn selected;`)(...Object.values(bindings)) as T;
  }
  function callback<T>(callbackName: string, bindings: Record<string, unknown>): T {
    const declaration = block.statements.find((statement): statement is ts.FunctionDeclaration => ts.isFunctionDeclaration(statement) && statement.name?.text === callbackName);
    const variable = block.statements.filter(ts.isVariableStatement).flatMap((statement) => [...statement.declarationList.declarations])
      .find((item) => ts.isIdentifier(item.name) && item.name.text === callbackName);
    const node = declaration ?? variable?.initializer;
    if (!node) throw new Error(`Missing ${name}.${callbackName}`);
    return execute(node, { useCallback: (fn: unknown) => fn, ...bindings });
  }
  return { source, block, execute, callback };
}

const app = component("../App.tsx", "App");
const editorComponent = component("../views/project-center/PreviewPane.tsx", "TextChangeEditor");
const valuesComponent = component("../views/project-center/ValueEditor.tsx", "ValueEditor");
const bytes = (text: string) => [...new TextEncoder().encode(text)];
const draftKey = "4:9";

function fileHarness(original: string, path = "README.md") {
  let current = original;
  let preview: FilePreview = {
    nodeId: 9, projectId: 4, path, displayPath: path, displayName: path, mode: "source", state: "ready", fileKind: "markdown",
    truncated: false, previewLimitBytes: 10000, wasRevealed: false, source: original, headings: [], links: []
  };
  const engine = createEditingFixtureApi({ read: () => ({ nodeId: 9, projectId: 4, path, body: current }), replace(_nodeId, expected, next) {
    if (current !== expected) throw new Error("Synthetic stale bytes");
    current = next;
  } });
  const api = {
    fileEditPreview: vi.fn(engine.fileEditPreview), writeFileContent: vi.fn(engine.writeFileContent),
    editableValues: vi.fn(engine.editableValues), previewValueEdit: vi.fn(engine.previewValueEdit), applyValueEdit: vi.fn(engine.applyValueEdit)
  };
  const seed = app.block.statements.filter(ts.isExpressionStatement).map((statement) => statement.expression)
    .find((node): node is ts.CallExpression => ts.isCallExpression(node) && node.expression.getText(app.source) === "useEffect" && node.arguments[0]?.getText(app.source).includes('dispatchFileDraft({ type: "open"'));
  if (!seed) throw new Error("Missing real draft-seeding effect");
  const open = () => app.execute<() => void>(seed.arguments[0], {
    previewMode: "edit", preview, projects: [{ id: 4, name: "Synthetic", path: "fixture://synthetic" }], dispatchFileDraft, textEncodingEditable
  })();
  open();
  const onChange = app.callback<(text: string) => void>("setEditDraft", { activeDraftKey: draftKey, nativeClosePendingRef: { current: false }, dispatchFileDraft });
  let inputHandler: ts.Expression | undefined;
  const findInput = (node: ts.Node) => {
    if (ts.isJsxAttribute(node) && node.name.getText(editorComponent.source) === "onChange" && node.initializer && ts.isJsxExpression(node.initializer)
      && node.initializer.expression?.getText(editorComponent.source).includes("editor.onChange")) inputHandler = node.initializer.expression;
    ts.forEachChild(node, findInput);
  };
  findInput(editorComponent.block);
  if (!inputHandler) throw new Error("Missing real Text draft input handler");
  const input = editorComponent.execute<(event: { target: { value: string } }) => void>(inputHandler, { editor: { onChange } });
  let review: FileEditPreview | null = null;
  let undo: { nodeId: number; projectId: number; previous: string; applied: string } | null = null;
  const setStatusText = vi.fn();
  const common = () => ({
    changesUnlocked: true, preview, activeDraft: getFileDraftSnapshot()[draftKey], activeDraftKey: draftKey,
    editDraft: getFileDraftSnapshot()[draftKey].text, dispatchFileDraft, api, beginFileWrite, setStatusText,
    setEditSaving: vi.fn(), setEditUndo: (next: typeof undo) => { undo = next; },
    setPreview: (update: (value: FilePreview) => FilePreview) => { preview = update(preview); }, invalidatePreviewCache: vi.fn(),
    refreshWrittenFile: vi.fn(async () => undefined)
  });
  const reviewChange = () => editorComponent.callback<() => Promise<void>>("reviewDraft", {
    preview, editor: { draft: getFileDraftSnapshot()[draftKey].text }, baseline: getFileDraftSnapshot()[draftKey].baseline,
    api, reviewRequestRef: { current: 0 }, setReviewing: vi.fn(), setReviewError: vi.fn(), setReview: (next: FileEditPreview | null) => { review = next; }
  })();
  const apply = () => editorComponent.callback<() => Promise<void>>("applyReviewed", {
    review, editor: { onSave: app.callback<(hash: string) => Promise<boolean>>("saveEditedFile", common()) },
    setReview: (next: FileEditPreview | null) => { review = next; }
  })();
  const restore = () => app.callback<() => Promise<void>>("undoEditedFile", { ...common(), editUndo: undo, requestConfirm: vi.fn(async () => true), fileDraftKey: () => draftKey })();
  return { api, engine, input: (text: string) => input({ target: { value: text } }), open, reviewChange, apply, restore, setStatusText,
    body: () => current, draft: () => getFileDraftSnapshot()[draftKey], externallyChange: (text: string) => { current = text; } };
}

beforeEach(() => { setEditClosing(false); setEditCloseReady(true); dispatchFileDraft({ type: "discard-all" }); discardAllValueDrafts(); });
afterEach(() => { expect(hasPendingFileWrites()).toBe(false); setEditCloseReady(false); dispatchFileDraft({ type: "discard-all" }); discardAllValueDrafts(); });

describe("manual Markdown bytes through real input, draft store, review, apply and Undo", () => {
  it.each(["README.md", "guide.markdown", "component.mdx"])("preserves an original BOM when all visible text is replaced in %s", async (path) => {
    const original = "\uFEFF# Ação 日本語\r\nold\r\n";
    const expected = "\uFEFF# Ação 日本語\r\nnew\r\n";
    const h = fileHarness(original, path);
    // Selecting all and replacing the visible text does not carry its hidden BOM.
    h.input("# Ação 日本語\nnew\n");
    expect(h.draft().text).toBe(expected);
    expect(h.draft().baseline).toBe(original);
    await h.reviewChange();
    expect(h.api.fileEditPreview).toHaveBeenCalledExactlyOnceWith(9, expected, original);
    expect(h.body()).toBe(original);
    await h.apply();
    expect(h.api.writeFileContent).toHaveBeenCalledExactlyOnceWith(9, expected, "manual", original, expect.stringMatching(/^synthetic-sha256:/));
    expect(bytes(h.body())).toEqual(bytes(expected));
    expect(bytes(h.body()).slice(0, 3)).toEqual([239, 187, 191]);
    await h.restore();
    expect(bytes(h.body())).toEqual(bytes(original));
    expect(h.draft()).toMatchObject({ baseline: original, text: original });
  });

  it.each(["\r\n", "\n", "\r"])("retains the uniform %j convention and BOM during an ordinary character edit", async (ending) => {
    const original = `\uFEFF# A${ending}old${ending}`;
    const expected = `\uFEFF# A${ending}new${ending}`;
    const h = fileHarness(original);
    h.input("\uFEFF# A\nnew\n");
    await h.reviewChange();
    await h.apply();
    expect(bytes(h.body())).toEqual(bytes(expected));
    expect(mixedLineEndingChange(original, h.body())).toBeNull();
  });

  it("does not invent a BOM, or remove one explicitly supplied to a BOM-less draft", async () => {
    const h = fileHarness("# Original\r\n");
    h.input("# Replacement\n");
    expect(h.draft().text).toBe("# Replacement\r\n");
    h.input("\uFEFF# Replacement\n");
    await h.reviewChange();
    await h.apply();
    expect(h.body()).toBe("\uFEFF# Replacement\r\n");
    await h.restore();
    expect(h.body()).toBe("# Original\r\n");
    expect(h.draft()).toMatchObject({ baseline: "# Original\r\n", text: "# Original\r\n" });
  });

  it("does not turn a replacement with identical visible text into a BOM-only change", () => {
    const original = "\uFEFF# A\r\nold\r\n";
    const h = fileHarness(original);
    h.input("# A\nold\n");
    expect(h.draft().text).toBe(h.draft().baseline);
    expect(h.body()).toBe(original);
    expect(h.api.fileEditPreview).not.toHaveBeenCalled();
    expect(h.api.writeFileContent).not.toHaveBeenCalled();
  });

  it("keeps the BOM when replacing with empty text without duplicating a supplied marker", () => {
    const h = fileHarness("\uFEFFold");
    h.input("");
    expect(h.draft().text).toBe("\uFEFF");
    h.input("\uFEFFnew");
    expect(h.draft().text).toBe("\uFEFFnew");
  });

  it("retains BOM while disclosing mixed-ending normalization, and Undo restores exact separators", async () => {
    const original = "\uFEFF# A\r\none\ntwo\r";
    const h = fileHarness(original);
    h.input("# A\nchanged\nadded\ntwo\n");
    const notice = mixedLineEndingChange(h.draft().baseline, h.draft().text)!;
    // FN-6: unchanged lines keep their own ending; the changed and added lines
    // take the ending the file uses most (CRLF on a tie), and the notice says so.
    expect(notice).toEqual({ before: { crlf: 1, lf: 1, cr: 1 }, after: { crlf: 3, lf: 0, cr: 1 }, resultingConvention: "mixed" });
    expect(renderToStaticMarkup(createElement(LineEndingChangeNotice, { change: notice }))).toContain("Original: 1 CRLF (Windows), 1 LF, 1 CR (legacy). Your edit: 3 CRLF, 0 LF, 1 CR.");
    await h.reviewChange();
    await h.apply();
    expect(h.body()).toBe("\uFEFF# A\r\nchanged\r\nadded\r\ntwo\r");
    await h.restore();
    expect(bytes(h.body())).toEqual(bytes(original));
  });
});

function valuesHarness(original: string) {
  const h = fileHarness(original, "package.json");
  let set: EditableValueSet | null = null;
  let pending: { value: EditableValue; draftKey: string; request: ValueEditRequest; preview: FileEditPreview } | null = null;
  let error: string | null = null;
  const setStatusText = vi.fn();
  const onFileMutated = vi.fn();
  const scopeRef = { current: draftKey };
  const loadVersion = { current: 0 };
  const reviewVersion = { current: 0 };
  const bindings = (): Record<string, unknown> => ({
    projectId: 4, nodeId: 9, authorized: true, api: h.api, scopeRef, loadVersion, reviewVersion,
    beginFileWrite, fileNameForWrite, completeValueDraftApply, reconcileValueDrafts, set, retained: getValueDraftSnapshot()[draftKey], pending,
    setSet: (next: EditableValueSet | null) => { set = next; }, setPending: (next: typeof pending) => { pending = next; },
    setError: (next: string | null) => { error = next; }, setLoading: vi.fn(), setSavingId: vi.fn(), setReviewingId: vi.fn(), setStatusText, onFileMutated
  });
  const load = () => valuesComponent.callback<() => Promise<void>>("load", bindings())();
  const review = (value: EditableValue) => valuesComponent.callback<(value: EditableValue) => Promise<void>>("review", {
    ...bindings(), requestFor: valuesComponent.callback<(value: EditableValue) => unknown>("requestFor", bindings())
  })(value);
  const apply = () => valuesComponent.callback<() => Promise<void>>("applyPending", {
    ...bindings(), load: valuesComponent.callback<() => Promise<void>>("load", bindings())
  })();
  return { ...h, load, review, applyValue: apply, set: () => set, error: () => error, onFileMutated };
}

describe("Values sends a bounded scalar request, not normalized whole-file text", () => {
  it.each(["\r\n", "\n", "\r", "mixed"])("preserves Unicode and %j separators outside a reviewed scalar", async (ending) => {
    const lines = ['{', '  "name": "Ação 日本語 🛩️",', '  "enabled": false', '}'];
    const original = ending === "mixed" ? `${lines[0]}\r\n${lines[1]}\n${lines[2]}\r${lines[3]}\r\n` : `${lines.join(ending)}${ending}`;
    const h = valuesHarness(original);
    await h.load();
    const set = h.set()!;
    const value = set.values.find((item) => item.path === "enabled")!;
    setValueDraft(4, set, value, "true");
    await h.review(value);
    const expectedRequest = { valueId: value.id, expectedSourceHash: set.sourceHash, expectedRawValue: "false", newValue: "true" };
    expect(h.api.previewValueEdit).toHaveBeenCalledExactlyOnceWith(9, expectedRequest);
    expect(h.body()).toBe(original);
    await h.applyValue();
    expect(h.api.applyValueEdit).toHaveBeenCalledExactlyOnceWith(9, expectedRequest, expect.stringMatching(/^synthetic-sha256:/));
    expect(bytes(h.body())).toEqual(bytes(original.replace("false", "true")));
    expect(countLineEndings(h.body())).toEqual(countLineEndings(original));
    expect(h.onFileMutated).toHaveBeenCalledExactlyOnceWith(9);
  });

  it("does not strip BOM or bypass a JSON Values parser refusal, and retains an earlier field draft", async () => {
    const original = '{\r\n  "enabled": false\r\n}\r\n';
    const h = valuesHarness(original);
    await h.load();
    const set = h.set()!;
    setValueDraft(4, set, set.values[0], "true");
    h.externallyChange(`\uFEFF${original}`);
    await h.load();
    expect(h.set()).toBeNull();
    expect(h.error()).toBeTruthy();
    expect(getValueDraftSnapshot()[draftKey].drafts[0].text).toBe("true");
    expect(h.body()).toBe(`\uFEFF${original}`);
    expect(h.api.previewValueEdit).not.toHaveBeenCalled();
    expect(h.api.applyValueEdit).not.toHaveBeenCalled();
    expect(h.api.writeFileContent).not.toHaveBeenCalled();
  });

  it("retains a Values draft when only the source line endings changed before review", async () => {
    const original = '{\r\n  "enabled": false\r\n}\r\n';
    const h = valuesHarness(original);
    await h.load();
    const set = h.set()!;
    const value = set.values[0];
    setValueDraft(4, set, value, "true");
    const external = original.replace(/\r\n/g, "\n");
    h.externallyChange(external);
    await h.review(value);
    expect(h.error()).toContain("source changed");
    expect(getValueDraftSnapshot()[draftKey].drafts[0]).toMatchObject({ text: "true", expectedSourceHash: set.sourceHash });
    expect(h.body()).toBe(external);
    expect(h.api.applyValueEdit).not.toHaveBeenCalled();
    expect(h.api.writeFileContent).not.toHaveBeenCalled();
  });
});
