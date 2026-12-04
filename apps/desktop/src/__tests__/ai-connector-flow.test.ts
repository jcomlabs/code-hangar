// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AI_SETUP_REQUEST_EVENT, consumeJevSetupFocus, peekJevSetupFocus, peekSecondOpinionSetupSection, requestAiSetup } from "../aiTasks";
import type { AgentActionRequest, AiProviderConfig } from "../types";
import { presentBackendMessage } from "../backendMessage";
import { switchProviderDraft, testThenSaveProvider } from "../views/AiAssist";
import { describeJevRequest } from "../views/DecisionProviderReview";
import {
  approvedRequestResult,
  automationActivityLabel,
  automationActivityTitle,
  commentApprovalBlockedReason
} from "../views/SettingsView";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
const settingsSource = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8");
const jevSettings = readFileSync(new URL("../views/DecisionProviderSettings.tsx", import.meta.url), "utf8");
const aiAssist = readFileSync(new URL("../views/AiAssist.tsx", import.meta.url), "utf8");

const LOCAL: AiProviderConfig = { mode: "local", baseUrl: "http://localhost:11434/v1", model: "qwen2.5-coder", format: "chat_completions" };

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

describe("Explain with AI settings: Test and save", () => {
  it("saves only after the test answered, with the same trimmed values", async () => {
    const test = deferred<void>();
    const calls: string[] = [];
    const save = vi.fn(async () => { calls.push("save"); });
    const run = testThenSaveProvider(
      { ...LOCAL, baseUrl: "  http://localhost:11434/v1 ", model: " qwen2.5-coder " },
      async (...args) => { calls.push(`test:${args.join("|")}`); await test.promise; },
      save
    );
    await Promise.resolve();
    expect(save).not.toHaveBeenCalled();
    test.resolve();
    await run;
    expect(calls).toEqual(["test:local|http://localhost:11434/v1|qwen2.5-coder|chat_completions", "save"]);
    expect(save).toHaveBeenCalledWith("local", "http://localhost:11434/v1", "qwen2.5-coder", "chat_completions");
  });

  it("never saves when the test fails, so 'Nothing was saved.' stays true", async () => {
    const save = vi.fn(async () => {});
    await expect(testThenSaveProvider(LOCAL, async () => { throw new Error("No answer from http://localhost:11434/v1."); }, save))
      .rejects.toThrow("No answer");
    expect(save).not.toHaveBeenCalled();
    // The card uses this helper, and its failure message is the one that claims nothing was saved.
    const testAndSave = aiAssist.slice(aiAssist.indexOf("const testAndSave = async"), aiAssist.indexOf("const saveKey = async"));
    expect(testAndSave).toContain("await testThenSaveProvider(");
    expect(testAndSave).toContain("Nothing was saved.");
    expect(testAndSave).not.toContain("api.aiProviderSet(config.mode");
  });
});

// QA build "b" 2026-09-24: a failed Codex test showed "Codex reported an error. No
// fallback was used." Both the settings test result and the Explain panel now show
// the backend's words through the presenter: a plain headline, the original reason
// on screen, and Codex's diagnostic output under Technical details.
describe("Explain with AI: failures keep the AI service's own reason visible", () => {
  it("shows test and save failures through the presenter, with what didn't change", () => {
    expect(aiAssist).toContain('import { BackendMessageDetails } from "../BackendMessageDetails";');
    const test = aiAssist.slice(aiAssist.indexOf("const test = async"), aiAssist.indexOf("const testAndSave = async"));
    expect(test).toContain('showFailure(err, "test these settings", "Your saved settings didn\'t change.")');
    const testAndSave = aiAssist.slice(aiAssist.indexOf("const testAndSave = async"), aiAssist.indexOf("const saveKey = async"));
    expect(testAndSave).toContain('showFailure(err, "test these settings", "Nothing was saved.")');
    expect(aiAssist).toContain("<BackendMessageDetails message={failure.raw} context={{ action: failure.action }} />");
  });

  it("shows a failed answer, a failed preview and a failed request through the presenter", () => {
    expect(aiAssist).toContain('<BackendMessageDetails message={task.error ?? ""} context={{ action: "get an answer" }} />');
    expect(aiAssist).toContain('<BackendMessageDetails className="ai-blocked" message={error} />');
    expect(aiAssist).toContain("<BackendMessageDetails className=\"ai-blocked\" message={disclosureError}");
    // The raw error is never printed next to a generic line any more.
    expect(aiAssist).not.toContain("<strong>The answer stopped before it finished.</strong> {task.error}");
  });

  // QA build "b" 2026-09-24: on an example project, Explain file with AI said "The file
  // is gone from its folder." hangar-api now says it's an example and sends nothing.
  it("says plainly that an example file isn't sent, and where Explain with AI works", () => {
    const api = readFileSync(new URL("../../../../crates/hangar-api/src/lib.rs", import.meta.url), "utf8");
    const refusal = "This is an example file, so Code Hangar didn't send it. Nothing was sent. Explain with AI works on files in your own projects: add a project first.";
    expect(api).toContain(`const EXAMPLE_FILE_NOT_SENT: &str = "${refusal}";`);
    const shown = presentBackendMessage(refusal);
    expect(shown.headline).toBe("This is an example file, so Code Hangar didn't send it.");
    expect([shown.detail, shown.nextStep].filter(Boolean).join(" ")).toBe("Nothing was sent. Explain with AI works on files in your own projects: add a project first.");
    expect(refusal).not.toContain("gone from its folder");
  });
});

describe("Explain with AI settings: one set of details per choice", () => {
  it("keeps what was typed for each choice and restores it on return", () => {
    const first = switchProviderDraft({}, LOCAL, "api");
    expect(first.next).toEqual({ mode: "api", baseUrl: "", model: "", format: "chat_completions" });
    const typedApi: AiProviderConfig = { mode: "api", baseUrl: "https://openrouter.ai/api/v1", model: "some/model", format: "chat_completions" };
    const back = switchProviderDraft(first.drafts, typedApi, "local");
    expect(back.next).toEqual(LOCAL);
    const again = switchProviderDraft(back.drafts, back.next, "api");
    expect(again.next).toEqual(typedApi);
  });

  it("never copies an online address into the on-this-PC fields, or anything into Codex", () => {
    const onlineTyped: AiProviderConfig = { mode: "api", baseUrl: "https://api.openai.com/v1", model: "gpt-5.6", format: "chat_completions" };
    const toLocal = switchProviderDraft({}, onlineTyped, "local");
    expect(toLocal.next.baseUrl).toBe("");
    expect(toLocal.next.model).toBe("");
    const toCodex = switchProviderDraft(toLocal.drafts, toLocal.next, "codex");
    expect(toCodex.next).toEqual({ mode: "codex", baseUrl: "", model: "", format: "codex_oauth" });
    // The input map is not changed in place.
    const drafts = {};
    switchProviderDraft(drafts, onlineTyped, "local");
    expect(drafts).toEqual({});
  });
});

describe("Connected AI apps: approving requests", () => {
  const request = (kind: string): Pick<AgentActionRequest, "kind" | "agentName"> => ({ kind, agentName: "Claude" });

  it("requires a backup folder to approve a comment edit, and keeps it optional for a delete", () => {
    expect(commentApprovalBlockedReason("comment_edit", false, null)).toContain("Editing needs a backup");
    expect(commentApprovalBlockedReason("comment_edit", true, null)).toContain("Editing needs a backup");
    expect(commentApprovalBlockedReason("comment_edit", false, "D:/backups")).toBeNull();
    expect(commentApprovalBlockedReason("comment_delete", true, null)).toContain("or untick Back up the comment first");
    expect(commentApprovalBlockedReason("comment_delete", false, null)).toBeNull();
    expect(commentApprovalBlockedReason("read_body", true, null)).toBeNull();
  });

  it("reports what a move actually did from the backend result", () => {
    const moved = approvedRequestResult(request("move_to_holding"), { resultJson: "{\"backupId\":1,\"moved\":3}" }, {});
    expect(moved.text).toContain("moved 3 files to the recovery folder");
    expect(moved.text).toContain("Anything that couldn't be moved stays in the project.");
    expect(moved.recovery).toBe(true);
    expect(approvedRequestResult(request("move_to_holding"), { resultJson: "{\"backupId\":1,\"moved\":1}" }, {}).text).toContain("moved 1 file to");
    // Without a readable count it never invents one.
    expect(approvedRequestResult(request("move_to_holding"), { resultJson: "not json" }, {}).text).toContain("moved the files to");
    expect(approvedRequestResult(request("comment_edit"), null, { backupDir: "D:/backups" }).text).toContain("backed up to D:/backups");
    expect(approvedRequestResult(request("read_body"), null, {}).recovery).toBe(false);
  });

  it("names unknown activity plainly and keeps the request id only in the tooltip", () => {
    expect(automationActivityLabel("request_move_to_holding")).toBe("Asked to move files to a recovery folder");
    expect(automationActivityLabel("some_new_method")).toBe("Other request");
    expect(automationActivityTitle({ method: "some_new_method", detail: "Refused." })).toBe("Refused. (some_new_method)");
    expect(automationActivityTitle({ method: "request_approved", detail: "You approved it." })).toBe("You approved it.");
  });

  it("keeps the reason visible when a refused approval also closed the request", async () => {
    // Execute the real callbacks from SettingsConnectedAppsView with controlled bindings.
    const source = ts.createSourceFile("SettingsView.tsx", settingsSource, ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
    const component = source.statements.find((node): node is ts.FunctionDeclaration => ts.isFunctionDeclaration(node) && node.name?.text === "SettingsConnectedAppsView");
    if (!component?.body) throw new Error("SettingsConnectedAppsView not found");
    const callback = (name: string) => {
      const declaration = component.body!.statements.filter(ts.isVariableStatement)
        .flatMap((statement) => [...statement.declarationList.declarations])
        .find((item) => ts.isIdentifier(item.name) && item.name.text === name);
      if (!declaration?.initializer) throw new Error(`Missing callback ${name}`);
      return ts.transpileModule(`const selected = (${declaration.initializer.getText(source)});`, {
        compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
      }).outputText;
    };
    const run = (pending: Array<{ id: number }>) => {
      let approvingId: number | null = 7;
      const setters = {
        setBusy: vi.fn(),
        setRequests: vi.fn(),
        setApprovingId: vi.fn((next: number | null | ((current: number | null) => number | null)) => { approvingId = typeof next === "function" ? next(approvingId) : next; }),
        setBackupDir: vi.fn(),
        setHoldingDir: vi.fn(),
        setError: vi.fn(),
        setRequestResult: vi.fn()
      };
      const connectorApi = {
        agentRequestResolve: vi.fn(async () => { throw new Error("The app that asked for this has lost its access since, so nothing was changed."); }),
        agentRequestsPending: vi.fn(async () => pending)
      };
      const bindings: Record<string, unknown> = { ...setters, requireConnectorApi: async () => connectorApi, approvedRequestResult, reloadRequests: vi.fn() };
      const execute = (name: string, extra: Record<string, unknown> = {}) => {
        const all = { ...bindings, ...extra };
        return new Function(...Object.keys(all), `${callback(name)}\nreturn selected;`)(...Object.values(all));
      };
      const closeIfNoLongerWaiting = execute("closeIfNoLongerWaiting");
      const finishApprove = execute("finishApprove", { closeIfNoLongerWaiting }) as (request: unknown, inputs: unknown) => Promise<void>;
      return { setters, connectorApi, finishApprove, approvingId: () => approvingId };
    };

    const gone = run([]);
    await gone.finishApprove({ id: 7, kind: "comment_edit", agentName: "Claude" }, { backupDir: "D:/b" });
    expect(gone.setters.setRequestResult).toHaveBeenCalledWith({
      text: "Claude's request is no longer waiting. The app that asked for this has lost its access since, so nothing was changed.",
      recovery: false
    });
    expect(gone.approvingId()).toBeNull();
    expect(gone.setters.setError).toHaveBeenLastCalledWith(null);

    const stillWaiting = run([{ id: 7 }]);
    await stillWaiting.finishApprove({ id: 7, kind: "comment_edit", agentName: "Claude" }, { backupDir: "D:/b" });
    expect(stillWaiting.setters.setRequestResult).not.toHaveBeenCalled();
    expect(stillWaiting.approvingId()).toBe(7);
    expect(stillWaiting.setters.setError).toHaveBeenLastCalledWith("The app that asked for this has lost its access since, so nothing was changed.");

    // A form whose request vanished (for example after the 4-second refresh) can't hide the error.
    expect(settingsSource).toContain("{error && (approvingId === null || !requests.some((request) => request.id === approvingId)) ?");
  });
});

describe("Set up links from the AI panels", () => {
  afterEach(() => {
    consumeJevSetupFocus();
    vi.unstubAllGlobals();
  });

  it("asks the shell for the setup page and hands the Jev card one scroll", () => {
    const target = new EventTarget();
    const seen: unknown[] = [];
    target.addEventListener(AI_SETUP_REQUEST_EVENT, (event) => seen.push((event as CustomEvent).detail));
    vi.stubGlobal("window", target);

    requestAiSetup("jev");
    expect(seen).toEqual(["jev"]);
    expect(peekSecondOpinionSetupSection()).toBe("jev");
    // Peeking (the Explain card) doesn't use it up; the Jev card takes it once.
    expect(peekJevSetupFocus()).toBe(true);
    expect(peekJevSetupFocus()).toBe(true);
    expect(consumeJevSetupFocus()).toBe(true);
    expect(consumeJevSetupFocus()).toBe(false);

    requestAiSetup("second-opinion");
    expect(peekSecondOpinionSetupSection()).toBe("second-opinion");
    expect(peekJevSetupFocus()).toBe(true);
    requestAiSetup();
    expect(seen).toEqual(["jev", "second-opinion", "provider"]);
    expect(peekSecondOpinionSetupSection()).toBeNull();
    expect(peekJevSetupFocus()).toBe(false);
  });

  it("scrolls the Jev card after the workspace scroll reset, and keeps Explain closed on the way there", () => {
    const effect = jevSettings.slice(jevSettings.indexOf("// Opened from \"Set up Second opinion\""), jevSettings.indexOf("function chooseRunsAt("));
    expect(effect).toContain("requestAnimationFrame(");
    expect(effect).toContain("cancelAnimationFrame(frame)");
    expect(effect.indexOf("consumeJevSetupFocus()")).toBeGreaterThan(effect.indexOf("requestAnimationFrame("));
    const keyCardMount = aiAssist.slice(aiAssist.indexOf("// Local backend reads only"), aiAssist.indexOf("if (!config)"));
    const peek = keyCardMount.indexOf("const jevIsDestination = peekJevSetupFocus();");
    expect(peek, "the Jev destination is no longer read before loading").toBeGreaterThan(-1);
    expect(peek).toBeLessThan(keyCardMount.indexOf("Promise.all"));
    expect(keyCardMount).toContain("if (c.mode === \"off\" && !jevIsDestination) openEnclosingSection(");
  });
});

describe("Waiting requests from AI apps", () => {
  it("looks for requests only in the AI Connector and only while bigger changes are allowed", () => {
    const block = app.slice(app.indexOf("const [aiRequestsEnabled, setAiRequestsEnabled]"), app.indexOf("const completeLearningTutorial"));
    const guard = block.indexOf("if (!connectorFrontendBuild || !aiRequestsEnabled) {");
    expect(guard).toBeGreaterThan(0);
    expect(block.indexOf("agentRequestsPending()")).toBeGreaterThan(guard);
    expect(block).toContain("window.clearTimeout(timer)");
    expect(app).toContain("onFullControlChange={setAiRequestsEnabled}");
    const toggle = settingsSource.slice(settingsSource.indexOf("const toggleFullControl = async"), settingsSource.indexOf("const toggleReadOnly = async"));
    const persisted = toggle.indexOf("await connectorApi.setMcpFullControlEnabled(next)");
    expect(persisted, "the toggle no longer saves the setting first").toBeGreaterThan(-1);
    expect(toggle.indexOf("onFullControlChange?.(next)")).toBeGreaterThan(persisted);
  });
});

describe("Jev request summary", () => {
  it("counts what the exact body carries, built like the Jev request", () => {
    const state = {
      facts: [{ id: "inventory" }, { id: "target" }, { id: "entry-0" }],
      coverageComplete: false,
      limitations: ["Inventory or reference evidence is incomplete."],
      blockers: [],
      executorEligibilityEstablished: false,
      scope: "Only the supplied preview was analysed."
    };
    const body = JSON.stringify({ model: "jev-1.13.0", state: JSON.stringify(state), questions: {} });
    expect(describeJevRequest(body)).toBe("3 findings from this cleanup check (file and folder names, kinds and sizes), 1 limit and 0 warnings. No full paths and no file contents.");
  });

  it("falls back to a claim that holds for any body", () => {
    expect(describeJevRequest("{\"model\":\"x\"}")).toBe("The findings from this cleanup check, exactly as shown below. No file contents.");
    expect(describeJevRequest("not json")).toBe("The findings from this cleanup check, exactly as shown below. No file contents.");
  });
});
