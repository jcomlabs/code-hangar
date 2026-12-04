import * as React from "react";
import { Children, cloneElement, isValidElement, type ReactElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; desktop runtime omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";

import { countLineEndings } from "../fileDrafts";
import type { EditableValue, EditableValueSet } from "../types";
import { discardAllValueDrafts, getValueDraftSnapshot, setValueDraft } from "../valueDrafts";
import { ValueEditorForm, ValueStringInput } from "../views/project-center/ValueEditor";
import { applyValueStringInput, hasMixedValueLineEndings, normalizeValueInput, type ValueInputSnapshot } from "../views/project-center/valueStringInput";

type Control = ReactElement<{
  id?: string;
  children?: ReactNode;
  value?: string;
  rows?: number;
  readOnly?: boolean;
  disabled?: boolean;
  type?: string;
  "aria-label"?: string;
  "aria-describedby"?: string;
  role?: string;
  onChange?: (event: { currentTarget: { value: string } }) => void;
  onPaste?: (event: { clipboardData: { getData: () => string } }) => void;
  onDragStart?: (event: { preventDefault: () => void }) => void;
  onDrop?: (event: { dataTransfer: { types: string[]; getData: () => string }; preventDefault: () => void }) => void;
}>;

// Execute the real small component with controlled hook storage, like the other
// byte-fidelity callback tests. No emulated DOM or WebView acceptance is claimed.
const source = ts.createSourceFile("ValueEditor.tsx", readFileSync(new URL("../views/project-center/ValueEditor.tsx", import.meta.url), "utf8"), ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
const stringComponent = source.statements.find((node): node is ts.FunctionDeclaration => ts.isFunctionDeclaration(node) && node.name?.text === "ValueStringInput");
const compiled = stringComponent ? ts.transpileModule(`const render = ${stringComponent.getText(source).replace(/^export /, "")};`, {
  compilerOptions: { target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.React }
}).outputText : null;

function expandStringComponent(node: ReactNode, hooks: unknown[]): ReactNode {
  if (!isValidElement<Control["props"]>(node)) return node;
  if (node.type === ValueStringInput) {
    if (!compiled) throw new Error("Missing real ValueStringInput component");
    let cursor = 0;
    const bindings = {
      React, props: node.props, countLineEndings, applyValueStringInput, hasMixedValueLineEndings, normalizeValueInput,
      useRef: (value: unknown) => { const index = cursor++; return hooks[index] ??= { current: value }; },
      useState: (value: unknown) => { const index = cursor++; if (!(index in hooks)) hooks[index] = value; return [hooks[index], (next: unknown) => { hooks[index] = next; }]; },
      useCallback: (fn: unknown) => fn
    };
    return new Function(...Object.keys(bindings), `${compiled}\nreturn render(props);`)(...Object.values(bindings)) as ReactNode;
  }
  return cloneElement(node, undefined, ...Children.toArray(node.props.children).map((child) => expandStringComponent(child, hooks)));
}

function elements(node: ReactNode): Control[] {
  return Children.toArray(node).flatMap((child) => {
    if (!isValidElement<Control["props"]>(child)) return [];
    return [child, ...elements(child.props.children)];
  });
}

function harness(original: string, format = "json", initialDraft?: string) {
  const value: EditableValue = { id: "string:8:40", label: "Message", path: "settings.message", kind: "string", displayValue: original, rawValue: JSON.stringify(original), startByte: 8, endByte: 40 };
  const valueSet: EditableValueSet = { nodeId: 7, path: `fixture://settings.${format}`, format, sourceHash: "original-source-hash", values: [value] };
  let drafts: Record<string, string> = initialDraft === undefined ? {} : { [value.id]: initialDraft };
  const onDraftChange = vi.fn((valueId: string, draft: string) => {
    drafts = { ...drafts, [valueId]: draft };
    setValueDraft(3, valueSet, value, draft);
  });
  const onReview = vi.fn();
  const hooks: unknown[] = [];
  const tree = (savingId: string | null = null, reviewingId: string | null = null) => expandStringComponent(ValueEditorForm({ valueSet, drafts, savingId, reviewingId, onDraftChange, onReview }), hooks) as ReactElement;
  const control = () => elements(tree()).find((element) => element.props.id === `value-${value.id}`)!;
  const review = () => elements(tree()).find((element) => element.type === "button")!;
  // Exercise the actual rendered handler with the LF-normalized value exposed by
  // a textarea. This is a component/model regression, not browser or disk proof.
  const input = (text: string, edit?: Pick<ValueInputSnapshot, "start" | "end" | "inputType"> & Partial<Pick<ValueInputSnapshot, "data" | "composing">>, paste?: string) => {
    const field = control();
    const listeners = new Map<string, (event: unknown) => void>();
    const target = {
      value: normalizeValueInput(field.props.value!), selectionStart: edit?.start ?? 0, selectionEnd: edit?.end ?? 0,
      addEventListener: (name: string, listener: (event: unknown) => void) => listeners.set(name, listener),
      removeEventListener: (name: string, listener: (event: unknown) => void) => { if (listeners.get(name) === listener) listeners.delete(name); }
    };
    const ref = (field as unknown as { ref?: (element: unknown) => void }).ref;
    ref?.(target);
    if (paste !== undefined) field.props.onPaste?.({ clipboardData: { getData: () => paste } });
    if (edit) listeners.get("beforeinput")?.({ inputType: edit.inputType, data: edit.data ?? null, isComposing: edit.composing ?? false, preventDefault: vi.fn() });
    target.value = normalizeValueInput(text);
    field.props.onChange?.({ currentTarget: target });
    ref?.(null);
    expect(listeners.size).toBe(0);
    return target.value;
  };
  return { value, valueSet, tree, control, review, input, onDraftChange, onReview, draft: () => drafts[value.id] };
}

afterEach(discardAllValueDrafts);

describe("Values string controls retain semantic line breaks", () => {
  it.each(["0x10", "1_000", "90071992547409931234567890", "2.5000"])("keeps numeric notation %s in a text control without conversion", (raw) => {
    const value: EditableValue = { id: "numeric", label: "Limit", path: "limit", kind: "number", displayValue: raw, rawValue: raw, startByte: 8, endByte: 8 + raw.length };
    const onDraftChange = vi.fn();
    const valueSet: EditableValueSet = { nodeId: 7, path: "fixture://settings.ts", format: "typescript", sourceHash: "original-hash", values: [value] };
    const tree = ValueEditorForm({ valueSet, drafts: {}, savingId: null, reviewingId: null, onDraftChange, onReview: vi.fn() });
    const input = elements(tree).find((element) => element.type === "input")!;
    expect(input.props.type).toBe("text");
    expect(input.props.value).toBe(raw);
    // This is an input callback, not a numeric HTML/browser sanitization model.
    (input.props.onChange as unknown as (event: { target: { value: string } }) => void)({ target: { value: `${raw}1` } });
    expect(onDraftChange).toHaveBeenCalledExactlyOnceWith(value.id, `${raw}1`);
    expect(value.rawValue).toBe(raw);
    expect(valueSet.sourceHash).toBe("original-hash");
  });

  it.each(["json", "toml", "typescript"])("uses a labelled textarea for multiline %s strings without applying anything", (format) => {
    const h = harness("first\nAção 日本語\n", format);
    expect(h.control().type).toBe("textarea");
    expect(h.control().props.value).toBe(h.value.displayValue);
    expect(h.control().props["aria-label"]).toBe("Message (settings.message)");
    expect(h.control().props.rows).toBe(3);
    expect(h.review().props.disabled).toBe(true);
    h.input("first\nEdited 日本語\n");
    expect(h.draft()).toBe("first\nEdited 日本語\n");
    expect(h.review().props.disabled).toBe(false);
    expect(h.onReview).not.toHaveBeenCalled();
    expect(renderToStaticMarkup(h.tree())).toContain('for="value-string:8:40"');
  });

  it.each(["\r\n", "\r", "\n"])("preserves a uniform %j convention through edits, deletion and retyping", (ending) => {
    const h = harness(`first${ending}second${ending}`);
    // React's controlled value must match the normalized DOM getter; otherwise
    // assigning CRLF after each keystroke can reset the selection/caret.
    expect(h.control().props.value).toBe("first\nsecond\n");
    h.input("first\nchanged\nextra\n");
    expect(h.draft()).toBe(`first${ending}changed${ending}extra${ending}`);
    const retained = getValueDraftSnapshot()["3:7"].drafts[0];
    expect(retained.text).toBe(h.draft());
    expect(retained.expectedSourceHash).toBe("original-source-hash");
    expect(retained.value.rawValue).toBe(h.value.rawValue);
    h.input("");
    expect(h.draft()).toBe("");
    h.input("new\nlines");
    expect(h.draft()).toBe(`new${ending}lines`);
    h.input(`first${ending}second${ending}`);
    expect(h.review().props.disabled).toBe(true);
  });

  it("keeps an ordinary single-line string compact while allowing exact LF and Unicode edits", () => {
    const h = harness("Olá");
    expect(h.control().type).toBe("textarea");
    expect(h.control().props.rows).toBe(1);
    h.input("Olá\n世界");
    expect(h.draft()).toBe("Olá\n世界");
    expect(h.control().props.rows).toBe(2);
    h.input("line\n".repeat(100));
    expect(h.control().props.rows).toBeLessThanOrEqual(6);
    expect(h.draft()).toBe("line\n".repeat(100));
  });

  it("treats a leading BOM character as string content, not a file signature to reinsert", () => {
    const h = harness("\uFEFFfirst\r\nsecond");
    h.input("first\nsecond");
    expect(h.draft()).toBe("first\r\nsecond");
    h.input("\uFEFFfirst\nsecond");
    expect(h.draft()).toBe(h.value.displayValue);
  });

  it.each(["first\r\nsecond\nlast", "first\rsecond\nlast", "first\r\nsecond\rlast"])("preserves all mixed separators in %j when replacing one selected word", (original) => {
    const h = harness(original);
    expect(h.control().type).toBe("textarea");
    expect(h.control().props.readOnly).not.toBe(true);
    expect(h.control().props.value).toBe(normalizeValueInput(original));
    const descriptionId = h.control().props["aria-describedby"];
    expect(descriptionId).toBeTruthy();
    expect(elements(h.tree()).some((element) => element.props.id === descriptionId)).toBe(true);
    const html = renderToStaticMarkup(h.tree());
    expect(html).toContain("Mixed line breaks");
    expect(html).toContain("New line breaks use LF");
    h.input("first\nchanged\nlast", { start: 6, end: 12, inputType: "insertText", data: "changed" });
    expect(h.draft()).toBe(original.replace("second", "changed"));
    expect(h.review().props.disabled).toBe(false);
  });

  it("rejects an unproved event without changing the exact existing draft or disabling its review", () => {
    const current = "first\r\nchanged\nlast";
    const h = harness("first\r\nsecond\nlast", "json", current);
    expect(h.input("unproved\nreplacement")).toBe(normalizeValueInput(current));
    expect(h.draft()).toBe(current);
    expect(h.control().props.readOnly).not.toBe(true);
    expect(h.review().props.disabled).toBe(false);
    expect(h.onDraftChange).not.toHaveBeenCalled();
    expect(elements(h.tree()).some((element) => element.props.role === "alert")).toBe(true);
    expect(renderToStaticMarkup(h.tree())).toContain("your text stays as it was");
    expect(h.control().props["aria-describedby"]).toContain("input-error");
    h.input("first\nverified\nlast", { start: 6, end: 13, inputType: "insertText", data: "verified" });
    expect(h.draft()).toBe("first\r\nverified\nlast");
    expect(elements(h.tree()).some((element) => element.props.role === "alert")).toBe(false);
  });

  it.each(["pasted\r\ntext", "pasted\rtext"])("captures and preserves the raw %j clipboard text before DOM normalization", (paste) => {
    const h = harness("first\r\nsecond\nlast");
    h.input(`first\n${normalizeValueInput(paste)}\nlast`, { start: 6, end: 12, inputType: "insertFromPaste" }, paste);
    expect(h.draft()).toBe(`first\r\n${paste}\nlast`);
    expect(h.onReview).not.toHaveBeenCalled();
  });

  it("cancels a mixed drag before deletion and refuses any attempted first half without losing text", () => {
    const original = "A\r\nB\nC";
    const h = harness(original, "json", original);
    const preventDefault = vi.fn();
    h.control().props.onDragStart?.({ preventDefault });
    expect(preventDefault).toHaveBeenCalledOnce();
    expect(h.draft()).toBe(original);
    expect(renderToStaticMarkup(h.tree())).toContain("Use Cut and Paste instead");
    // Even if a non-cancellable/programmatic change follows the prevented drag,
    // the mapper must refuse its deletion rather than commit half a move.
    expect(h.input("B\nC", { start: 0, end: 2, inputType: "deleteByDrag" })).toBe("A\nB\nC");
    expect(h.draft()).toBe(original);
    expect(h.onDraftChange).not.toHaveBeenCalled();
    const missingPayload = vi.fn();
    h.control().props.onDrop?.({ preventDefault: missingPayload, dataTransfer: { types: [], getData: () => "" } });
    expect(missingPayload).toHaveBeenCalledOnce();
    expect(h.draft()).toBe(original);
    expect(h.onDraftChange).not.toHaveBeenCalled();
    expect(renderToStaticMarkup(h.tree())).toContain("Only plain text can be dropped here");
  });

  it("keeps Cut/Paste available for mixed strings and normal drag moves available for uniform strings", () => {
    const mixed = harness("A\r\nB\nC");
    mixed.input("B\nC", { start: 0, end: 2, inputType: "deleteByCut" });
    expect(mixed.draft()).toBe("B\nC");
    mixed.input("B\nCA\n", { start: 3, end: 3, inputType: "insertFromPaste" }, "A\r\n");
    expect(mixed.draft()).toBe("B\nCA\r\n");
    const uniform = harness("A\r\nB\r\nC");
    const preventDefault = vi.fn();
    uniform.control().props.onDragStart?.({ preventDefault });
    uniform.control().props.onDrop?.({ preventDefault, dataTransfer: { types: [], getData: () => "" } });
    expect(preventDefault).not.toHaveBeenCalled();
    uniform.input("B\nC", { start: 0, end: 2, inputType: "deleteByDrag" });
    uniform.input("B\nCA\n", { start: 3, end: 3, inputType: "insertFromDrop" });
    expect(uniform.draft()).toBe("B\r\nCA\r\n");
  });

  it("retains saving and review gates without replacing the other typed controls", () => {
    const h = harness("old", "json", "new");
    const saving = elements(h.tree(h.value.id));
    expect(saving.find((element) => element.props.id === `value-${h.value.id}`)?.props.disabled).toBe(true);
    expect(saving.find((element) => element.type === "button")?.props.disabled).toBe(true);
    expect(elements(h.tree(null, "another-value")).find((element) => element.type === "button")?.props.disabled).toBe(true);
    const values = [
      { ...h.value, id: "number", kind: "number", displayValue: "3" },
      { ...h.value, id: "boolean", kind: "boolean", displayValue: "true" },
      { ...h.value, id: "color", kind: "color", displayValue: "#123456" }
    ];
    const controls = elements(ValueEditorForm({ valueSet: { ...h.valueSet, values }, drafts: {}, savingId: null, reviewingId: null, onDraftChange: h.onDraftChange, onReview: h.onReview }));
    expect(controls.filter((element) => element.type === "input").map((element) => element.props.type)).toEqual(["text", "checkbox", "text"]);
    expect(controls.some((element) => element.type === "textarea")).toBe(false);
  });
});
