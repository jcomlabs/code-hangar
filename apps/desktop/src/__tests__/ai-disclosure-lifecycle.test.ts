// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import { clearAiTask, getAiTask, startAiStreamingTask, startAiTask } from "../aiTasks";
import type { AiSendDisclosure } from "../types";

type Panel = "file" | "summary";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

function disclosure(model = "fixture-model-A"): AiSendDisclosure {
  return {
    method: "POST", url: "http://127.0.0.1:11434/v1/chat/completions",
    requestBody: JSON.stringify({ model }), fallbackRequestBody: null,
    transport: "fixture only", mode: "local", model, format: "chat_completions",
    sendChars: 10, estTokens: 3
  };
}

// Execute the real component callbacks/effect/JSX handlers with controlled promises.
// No copied request algorithm, mounted native app, IPC, provider or DOM shim is involved.
function componentSource(panel: Panel) {
  const fileName = panel === "file" ? "AiAssist" : "ProjectAiSummary";
  const componentName = panel === "file" ? "AiExplainPanel" : "ProjectAiSummary";
  const source = ts.createSourceFile(`${fileName}.tsx`, readFileSync(new URL(`../views/${fileName}.tsx`, import.meta.url), "utf8"), ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
  let component: ts.FunctionExpression | undefined;
  const visit = (node: ts.Node) => {
    if (ts.isFunctionExpression(node) && node.name?.text === componentName) component = node;
    ts.forEachChild(node, visit);
  };
  visit(source);
  if (!component) throw new Error(`Missing component ${componentName}`);
  const body = component.body;
  const variable = (name: string) => {
    const declaration = body.statements.filter(ts.isVariableStatement)
      .flatMap((statement) => [...statement.declarationList.declarations])
      .find((item) => ts.isIdentifier(item.name) && item.name.text === name);
    if (!declaration?.initializer) throw new Error(`Missing callback ${name}`);
    return declaration.initializer;
  };
  const layout = body.statements.filter(ts.isExpressionStatement).map((statement) => statement.expression)
    .find((node): node is ts.CallExpression => ts.isCallExpression(node) && node.expression.getText(source) === "useLayoutEffect");
  if (!layout) throw new Error("Missing committed-context invalidation");
  const handlers: ts.JsxAttribute[] = [];
  const visitHandler = (node: ts.Node) => {
    if (ts.isJsxAttribute(node) && ["onChange", "onClick"].includes(node.name.getText(source))) handlers.push(node);
    ts.forEachChild(node, visitHandler);
  };
  visitHandler(body);
  const execute = <T,>(node: ts.Node, bindings: Record<string, unknown>): T => {
    const { outputText } = ts.transpileModule(`const selected = (${node.getText(source)});`, {
      compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
    });
    return new Function(...Object.keys(bindings), `${outputText}\nreturn selected;`)(...Object.values(bindings)) as T;
  };
  return { source, variable, layout, handlers, execute };
}

function harness(panel: Panel) {
  const parsed = componentSource(panel);
  const state = { disclosure: null as AiSendDisclosure | null, error: null as string | null, busy: false };
  const requestRef = { current: 0 };
  const requests: ReturnType<typeof deferred<AiSendDisclosure>>[] = [];
  const prepare = vi.fn((..._args: unknown[]) => {
    const request = deferred<AiSendDisclosure>();
    requests.push(request);
    return request.promise;
  });
  const inference = deferred<string>();
  const taskKey = `disclosure-lifecycle-${panel}`;
  const scope: Record<string, unknown> = {
    canSend: true, blocked: false, preview: { blocked: [] }, projectId: 1,
    target: { kind: "file", nodeId: 101, path: "README.md" },
    key: taskKey, taskKey, title: "README.md", subtitle: "README.md",
    lens: "explain", level: "vibe", model: "fixture-model-A", providerModel: "fixture-model-A",
    providerMode: "local", config: { model: "fixture-model-A" }, estTokens: 3, hasKey: false
  };
  const setters = {
    setDisclosure: vi.fn((next: AiSendDisclosure | null) => { state.disclosure = next; }),
    setDisclosureError: vi.fn((next: string | null) => { state.error = next; }),
    setDisclosureBusy: vi.fn((next: boolean) => { state.busy = next; })
  };
  const readStream = vi.fn(() => inference.promise);
  const summarize = vi.fn(async () => ({ summary: await inference.promise, model: "fixture-model-A", estimatedInputTokens: 3 }));
  const onClose = vi.fn();
  const bindings = (): Record<string, unknown> => ({
    ...scope, ...setters, disclosure: state.disclosure, disclosureBusy: state.busy,
    disclosureRequestRef: requestRef, cancelDisclosure: cancel,
    useCallback: (callback: unknown) => callback,
    api: { aiSendDisclosure: prepare, aiReadStream: readStream },
    connectorApi: { aiSummarizeProjectDisclosure: prepare, aiSummarizeProject: summarize },
    startAiStreamingTask, startAiTask, onClose,
    setModel: (next: string) => { scope.model = next; },
    setLevel: (next: string) => { scope.level = next; },
    setLens: (next: string) => { scope.lens = next; }
  });
  let cancel!: () => void;
  cancel = parsed.execute<() => void>(parsed.variable("cancelDisclosure"), bindings());
  const commit = () => parsed.execute<() => () => void>(parsed.layout.arguments[0], bindings())();
  let cleanup = commit();
  const change = (next: Record<string, unknown>) => { cleanup(); Object.assign(scope, next); cleanup = commit(); };
  const review = () => parsed.execute<() => Promise<void>>(parsed.variable(panel === "file" ? "showDisclosure" : "reviewRequest"), bindings())();
  const send = () => parsed.execute<() => void>(parsed.variable(panel === "file" ? "send" : "summarize"), bindings())();
  const handler = (text: string) => {
    const attribute = parsed.handlers.find((candidate) => candidate.initializer && ts.isJsxExpression(candidate.initializer) && candidate.initializer.expression?.getText(parsed.source) === text)
      ?? parsed.handlers.find((candidate) => candidate.initializer?.getText(parsed.source).includes(text));
    if (!attribute?.initializer || !ts.isJsxExpression(attribute.initializer) || !attribute.initializer.expression) throw new Error(`Missing UI handler ${text}`);
    return parsed.execute<(event?: { target: { value: string } }) => void>(attribute.initializer.expression, bindings());
  };
  const clearSetterCalls = () => Object.values(setters).forEach((setter) => setter.mockClear());
  return { parsed, state, scope, prepare, requests, setters, cancel, change, review, send, handler, onClose,
    unmount: () => cleanup(), clearSetterCalls, inference, readStream, summarize, taskKey };
}

describe.each(["file", "summary"] as const)("%s exact-request preparation lifecycle", (panel) => {
  it("accepts the current response and reports its current failure without sending", async () => {
    const h = harness(panel);
    const pending = h.review();
    expect(h.state.busy).toBe(true);
    h.requests[0].resolve(disclosure());
    await pending;
    expect(h.state).toEqual({ disclosure: disclosure(), error: null, busy: false });
    h.cancel();
    const failed = h.review();
    h.requests[1].reject(new Error("fixture preparation failed"));
    await failed;
    expect(h.state).toEqual({ disclosure: null, error: "fixture preparation failed", busy: false });
    expect(h.readStream).not.toHaveBeenCalled();
    expect(h.summarize).not.toHaveBeenCalled();
  });

  it.each(["resolve", "reject"] as const)("ignores stale %s and finally after a scope change", async (outcome) => {
    const h = harness(panel);
    const pending = h.review();
    h.change({ level: "engineer" });
    h.clearSetterCalls();
    if (outcome === "resolve") h.requests[0].resolve(disclosure("old-model"));
    else h.requests[0].reject(new Error("old failure"));
    await pending;
    expect(h.state).toEqual({ disclosure: null, error: null, busy: false });
    for (const setter of Object.values(h.setters)) expect(setter).not.toHaveBeenCalled();
  });

  it("does not accept the first A after navigating A → B → A", async () => {
    const h = harness(panel);
    const oldA = h.review();
    const original = { projectId: 1, target: h.scope.target, key: h.scope.key };
    h.change({ projectId: 2, target: { kind: "file", nodeId: 201 }, key: "other-file" });
    h.change(original);
    h.requests[0].resolve(disclosure("stale-A"));
    await oldA;
    expect(h.state.disclosure).toBeNull();
    const freshA = h.review();
    h.requests[1].resolve(disclosure("fresh-A"));
    await freshA;
    expect(h.state.disclosure?.model).toBe("fresh-A");
  });

  it.each(["resolve", "reject"] as const)("an old %s/finally cannot clear a newer request's busy state", async (outcome) => {
    const h = harness(panel);
    const old = h.review();
    h.change({ level: "engineer" });
    const current = h.review();
    h.clearSetterCalls();
    if (outcome === "resolve") h.requests[0].resolve(disclosure("old"));
    else h.requests[0].reject(new Error("old failure"));
    await old;
    expect(h.state.busy).toBe(true);
    for (const setter of Object.values(h.setters)) expect(setter).not.toHaveBeenCalled();
    h.requests[1].resolve(disclosure("current"));
    await current;
    expect(h.state).toEqual({ disclosure: disclosure("current"), error: null, busy: false });
  });

  it.each(["cancel", "unmount"] as const)("does not update disposed preparation after %s", async (action) => {
    const h = harness(panel);
    const pending = h.review();
    if (action === "cancel") h.handler("cancelDisclosure")();
    else h.unmount();
    h.clearSetterCalls();
    h.requests[0].reject(new Error("late failure"));
    await pending;
    for (const setter of Object.values(h.setters)) expect(setter).not.toHaveBeenCalled();
  });

  it("invalidates synchronously in the real control handler before the next commit", async () => {
    const h = harness(panel);
    const pending = h.review();
    const control = panel === "file" ? "setModel(event.target.value)" : "setLevel(event.target.value)";
    h.handler(control)({ target: { value: panel === "file" ? "fixture-new-model" : "engineer" } });
    h.requests[0].resolve(disclosure("fixture-model-A"));
    await pending;
    expect(h.state.disclosure).toBeNull();
    expect(h.state.busy).toBe(false);
  });

  it("keeps already-dispatched AI work alive after preparation cancel and unmount", async () => {
    const h = harness(panel);
    clearAiTask(h.taskKey);
    const prepared = h.review();
    h.requests[0].resolve(disclosure());
    await prepared;
    h.send();
    expect(getAiTask(h.taskKey)?.status).toBe("pending");
    h.cancel();
    h.unmount();
    h.inference.resolve("Approved fixture answer");
    await vi.waitFor(() => expect(getAiTask(h.taskKey)?.status).toBe("done"));
    expect(getAiTask(h.taskKey)?.result).toBe("Approved fixture answer");
    expect(panel === "file" ? h.readStream : h.summarize).toHaveBeenCalledOnce();
    clearAiTask(h.taskKey);
  });

  it("wires committed invalidation to every request-defining input and unmount cleanup", () => {
    const h = harness(panel);
    const deps = h.parsed.layout.arguments[1];
    expect(ts.isArrayLiteralExpression(deps)).toBe(true);
    const names = (deps as ts.ArrayLiteralExpression).elements.map((item) => item.getText(h.parsed.source));
    const expected = panel === "file"
      ? ["cancelDisclosure", "key", "lens", "level", "model", "target", "config", "hasKey"]
      : ["cancelDisclosure", "projectId", "level", "providerModel", "providerMode"];
    expect(names).toEqual(expected);
    expect(h.parsed.variable("cancelDisclosure").getText(h.parsed.source)).not.toMatch(/clearAiTask|startAiTask|startAiStreamingTask/);
  });
});

describe("file compose controls", () => {
  it("describes the disclosed fallback as request bytes, not a provider response", () => {
    const { source } = componentSource("file");
    expect(source.text).toContain("data-help=\"Shows the one-piece version of this same request. If the streamed answer can't be read, Code Hangar sends this exact request once instead.\"");
    expect(source.text).not.toContain("provider's fallback response body");
  });

  it("sends only to the address shown in the request, and drops a shown request when General AI changes", async () => {
    const h = harness("file");
    clearAiTask(h.taskKey);
    const prepared = h.review();
    h.requests[0].resolve(disclosure());
    await prepared;
    h.send();
    expect(h.readStream).toHaveBeenCalledOnce();
    expect((h.readStream.mock.calls[0] as unknown[])[5]).toBe(disclosure().url);
    h.inference.resolve("fixture");
    await vi.waitFor(() => expect(getAiTask(h.taskKey)?.status).toBe("done"));
    clearAiTask(h.taskKey);
    const text = h.parsed.source.text;
    expect(text).toContain("window.addEventListener(AI_PROVIDER_CHANGED_EVENT, changed)");
    expect(text).toContain("const changed = () => { cancelDisclosure(); setProviderRevision((n) => n + 1); };");
    expect(text).toContain("}, [key, target, providerRevision]);");
  });

  it.each(["setLevel(event.target.value",'setLens("review")', 'setLens("explain")', "onClose()"])("invalidates preparation through %s", async (control) => {
    const h = harness("file");
    const pending = h.review();
    h.handler(control)({ target: { value: "engineer" } });
    h.requests[0].resolve(disclosure("old"));
    await pending;
    expect(h.state.disclosure).toBeNull();
    if (control === "onClose()") expect(h.onClose).toHaveBeenCalledOnce();
  });
});
