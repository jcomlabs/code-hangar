// @ts-expect-error Node is used only by Vitest.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
const source = ts.createSourceFile("Review.tsx", readFileSync(new URL("../views/DecisionProviderReview.tsx", import.meta.url), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
function actual(name: string, bindings: Record<string, unknown>): () => Promise<void> {
  let declaration: ts.FunctionDeclaration | undefined;
  const visit = (node: ts.Node) => { if (ts.isFunctionDeclaration(node) && node.name?.text === name) declaration = node; ts.forEachChild(node, visit); };
  visit(source);
  if (!declaration) throw new Error(`Missing ${name}`);
  const js = ts.transpileModule(declaration.getText(source), { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
  return new Function(...Object.keys(bindings), `${js}; return ${name};`)(...Object.values(bindings));
}
const disclosure = { url: "https://api.typesafe.ai/v1/systemone", requestBody: "evidence", transport: "api", evidenceFingerprint: "first", source: "jev", answeredBy: "Jev", destination: "typesafe" };
function bindings() { return { busy: false, preview: disclosure as typeof disclosure | null, place: { planJobId: "plan-1" }, ask: null as "jev" | "general" | null, generation: { current: 0 }, sendId: { current: "" }, invoke: vi.fn(), setBusy: vi.fn(), setAdvice: vi.fn(), setPreview: vi.fn(), setMessage: vi.fn(), onCheckOutdated: vi.fn() }; }
describe("explicit second opinion review lifecycle", () => {
  it("preview does not send evidence or read credentials", async () => {
    const b = bindings(); b.invoke.mockResolvedValue(disclosure);
    await actual("prepare", b)();
    expect(b.invoke.mock.calls).toEqual([["decision_provider_preview", { planJobId: "plan-1" }]]);
    expect(b.setPreview).toHaveBeenLastCalledWith(disclosure);
  });
  it("cannot send without a preview", async () => {
    const b = bindings(); b.preview = null; await actual("send", b)(); expect(b.invoke).not.toHaveBeenCalled();
  });
  it("rejects a result bound to different evidence", async () => {
    const b = bindings(); b.invoke.mockResolvedValue({ evidenceFingerprint: "different" }); await actual("send", b)();
    expect(b.setAdvice).not.toHaveBeenCalled(); expect(b.setMessage).toHaveBeenLastCalledWith(expect.stringContaining("findings changed while waiting for the answer"));
  });
  it("dismissal prevents a late response becoming visible", async () => {
    const b = bindings(); let resolve!: (v: unknown) => void;
    b.invoke.mockReturnValue(new Promise((done) => { resolve = done; }));
    const pending = actual("send", b)(); b.busy = true; await actual("dismiss", b)();
    resolve({ evidenceFingerprint: "first", choice: "yes" }); await pending;
    expect(b.setAdvice.mock.calls).toEqual([[null]]);
    expect(b.setMessage).toHaveBeenLastCalledWith(expect.stringContaining("Code Hangar will ignore its answer"));
  });
  // Review of 2026-09-25: a Stop pressed before the backend registered the send was lost. Stop
  // now names the send it stops, and the backend keeps that Stop for the send it names.
  it("Stop right after Send names that very send", async () => {
    const b = bindings(); b.invoke.mockReturnValueOnce(new Promise(() => undefined)).mockResolvedValue(false);
    void actual("send", b)(); b.busy = true; await actual("dismiss", b)();
    const [sent, stopped] = b.invoke.mock.calls as Array<[string, { sendId?: string }]>;
    expect(sent?.[0]).toBe("decision_provider_send");
    expect(stopped?.[0]).toBe("decision_provider_cancel");
    expect(sent?.[1].sendId).toMatch(/^send-/);
    expect(stopped?.[1].sendId).toBe(sent?.[1].sendId);
    // The next send is a new one: an old Stop can never reach it.
    void actual("send", b)();
    const next = b.invoke.mock.calls.at(-1) as [string, { sendId?: string }];
    expect(next[1].sendId).not.toBe(sent?.[1].sendId);
  });
  it("cancels an unsent preview without implying a remote request", async () => {
    const b = bindings(); await actual("dismiss", b)();
    expect(b.invoke).not.toHaveBeenCalled();
    expect(b.setPreview).toHaveBeenLastCalledWith(null);
    expect(b.setMessage).toHaveBeenLastCalledWith("Preview cancelled. Nothing was sent.");
  });
  it("Stop waiting stops the send itself, and says exactly what it can still withhold", async () => {
    const b = bindings(); b.busy = true; b.invoke.mockResolvedValue(true);
    await actual("dismiss", b)();
    // The backend checks this stop immediately before anything is sent.
    expect(b.invoke.mock.calls).toEqual([["decision_provider_cancel", { planJobId: "plan-1", sendId: "" }]]);
    expect(b.setMessage).toHaveBeenLastCalledWith("Stopped. If Code Hangar hadn't started sending the request yet, it won't be sent. If it had, it can't be taken back, and Code Hangar will ignore its answer.");
    expect(b.setPreview).toHaveBeenLastCalledWith(null);
    expect(b.setBusy).toHaveBeenLastCalledWith(false);
  });
  it("Stop waiting on a send through Codex says Code Hangar told Codex to stop, without promising the findings stayed", async () => {
    const b = bindings(); b.busy = true; b.preview = { ...disclosure, source: "explain_ai", destination: "codex" };
    b.invoke.mockRejectedValue("nothing on its way");
    await actual("dismiss", b)();
    expect(b.invoke).toHaveBeenCalledWith("decision_provider_cancel", { planJobId: "plan-1", sendId: "" });
    expect(b.invoke).toHaveBeenCalledTimes(1);
    expect(b.setMessage).toHaveBeenLastCalledWith("Stopped. Code Hangar told Codex to stop. If Codex stops before passing the findings on, they stay on this PC. Anything already sent can't be taken back, and Code Hangar will ignore its answer.");
    // Codex may still pass the findings on in the moment after Stop, so the message never
    // promises they weren't sent (review finding: a stop can land just before Codex's last step).
    const said = String(b.setMessage.mock.calls.at(-1)?.[0]);
    expect(said).not.toMatch(/won't be sent|never|weren't sent|nothing was sent/i);
  });
  it.each([
    "Jev couldn't be reached. No other AI was asked.",
    "Jev's answer couldn't be read, so it was ignored.",
    "Unexpected Jev model revision. Review compatibility before using its advice.",
    "The Jev-compatible service returned HTTP 503. No other AI was asked.",
    "The AI's answer couldn't be read, so it was ignored. Nothing changed."
  ])("clears send authority after gateway failure: %s", async (error) => {
    const b = bindings(); b.invoke.mockRejectedValue(error);
    await actual("send", b)();
    expect(b.invoke).toHaveBeenCalledTimes(1);
    expect(b.setPreview).toHaveBeenLastCalledWith(null);
    expect(b.setAdvice).not.toHaveBeenCalled();
    expect(b.setBusy).toHaveBeenLastCalledWith(false);
    expect(b.setMessage).toHaveBeenLastCalledWith(error);
  });
  it.each([
    ["prepare", "Files changed since the cleanup check. Press Check again before you ask for a second opinion."],
    ["send", "Files changed since the cleanup check, so nothing was sent. Press Check again, then ask again."],
    ["send", "The findings changed while waiting for the answer, so Code Hangar ignored the answer. Press Check again, then ask again."]
  ])("a %s refusal that asks for Check again unlinks the backup, so Check again isn't disabled: %s", async (step, error) => {
    const b = bindings(); b.invoke.mockRejectedValue(error);
    await actual(step, b)();
    expect(b.setMessage).toHaveBeenLastCalledWith(error);
    expect(b.onCheckOutdated).toHaveBeenCalledOnce();
  });
  it("leaves the backup linked for a failure that has nothing to do with the check", async () => {
    const b = bindings(); b.invoke.mockRejectedValue("Jev couldn't be reached. No other AI was asked.");
    await actual("send", b)();
    expect(b.onCheckOutdated).not.toHaveBeenCalled();
  });
  it("ignores a late failure after dismissal and a fresh preview", async () => {
    const b = bindings(); let reject!: (error: string) => void;
    b.invoke.mockReturnValueOnce(new Promise((_, fail) => { reject = fail; }));
    const pending = actual("send", b)(); b.busy = true;
    await actual("dismiss", b)(); b.busy = false;
    b.invoke.mockResolvedValue(disclosure); await actual("prepare", b)();
    reject("Late transport failure"); await pending;
    expect(b.setPreview).toHaveBeenLastCalledWith(disclosure);
    expect(b.setMessage).toHaveBeenLastCalledWith("");
  });
});
