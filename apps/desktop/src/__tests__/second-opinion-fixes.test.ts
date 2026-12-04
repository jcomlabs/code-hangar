// @ts-expect-error Node is used only by Vitest.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";

import { presentBackendMessage } from "../backendMessage";
import { CODEX_OPTION } from "../views/aiOptionCopy";
import { hasTechnicalDetails } from "../views/DecisionProviderReview";
import { AI_PROVIDER_CHANGED_EVENT as ANNOUNCED_EVENT, announceAiProviderSaved } from "../aiTasks";
import { AI_PROVIDER_CHANGED_EVENT, compatibleKeyPlaceholder, jevConfigToSave, JEV_KEY_SLOT, readSecondOpinionConfig, sourceSavedMessage } from "../views/DecisionProviderSettings";

// Review fixes for Second opinion (24 Sep, the navigation contract), now with the two AI
// entries (Jev and General AI): a failed save never replaces a working key, each key is kept for
// one place, Stop stops the send, the Codex request is described honestly, and no raw backend
// word reaches the screen.

const read = (file: string) => readFileSync(new URL(`../views/${file}`, import.meta.url), "utf8") as string;
const settings = read("DecisionProviderSettings.tsx");
const review = read("DecisionProviderReview.tsx");

describe("the default entry of Second opinion", () => {
  it("states what happens after saving each default", () => {
    expect(sourceSavedMessage("off")).toBe("Second opinion is off. Nothing will be sent.");
    expect(sourceSavedMessage("jev")).toBe("Second opinion asks Jev unless you pick General AI when you ask. Nothing was sent.");
    expect(sourceSavedMessage("general")).toBe("Second opinion asks General AI unless you pick Jev when you ask. Nothing was sent.");
  });
  it("reads a saved default this version doesn't know as off, never as a guess", () => {
    expect(readSecondOpinionConfig({ source: "jev", jev: { runsAt: "openrouter" } })).toEqual({ source: "jev", jev: { runsAt: "openrouter", address: "", model: "" } });
    expect(readSecondOpinionConfig({ source: "someday", jev: null })).toEqual({ source: "off", jev: null });
    expect(readSecondOpinionConfig({ source: "jev", jev: { runsAt: "moon" } })).toEqual({ source: "off", jev: null });
    expect(readSecondOpinionConfig({ mode: "jev", baseUrl: "https://api.typesafe.ai/v1/systemone" })).toEqual({ source: "off", jev: null });
    expect(readSecondOpinionConfig(null)).toEqual({ source: "off", jev: null });
  });

  it("keeps a typed key for one place only", () => {
    expect(JEV_KEY_SLOT).toEqual({ typesafe: "jev", openrouter: "jev_openrouter", address: "jev_compatible" });
    const choose = settings.slice(settings.indexOf("function chooseRunsAt("), settings.indexOf("async function saveJev("));
    expect(choose).toContain('if (next !== runsAt) setKey("");');
    expect(jevConfigToSave("typesafe", "https://x.example.com", "m")).toEqual({ runsAt: "typesafe" });
    expect(jevConfigToSave("address", " http://127.0.0.1:8080 ", " openjev-0.3 ")).toEqual({ runsAt: "address", address: "http://127.0.0.1:8080", model: "openjev-0.3" });
  });
});

describe("Jev at another address keeps its key for one server", () => {
  it("says whether a key is saved for the server typed now, or only for another one", () => {
    expect(compatibleKeyPlaceholder(true, true)).toBe("A key is saved for this server");
    expect(compatibleKeyPlaceholder(false, true)).toBe("Your saved key is for another server, so it isn't sent here");
    expect(compatibleKeyPlaceholder(false, false)).toBe("Leave empty if the server needs no key");
    expect(settings).not.toContain("for this address");
    expect(settings).toContain("It's kept for this server only (the same https:// or http://, server name and port).");
    expect(settings).toContain("sent only to the server it was saved for");
  });

  it("asks about the typed address, not the one saved last, and keeps an old server's key removable", () => {
    const effect = settings.slice(settings.indexOf("// Jev at another address keeps its key for one server"), settings.indexOf("// General AI is set up on this same page"));
    expect(effect).toContain('invoke<boolean>("decision_provider_key_status", { slot: "jev_compatible", address: typed })');
    expect(effect).toContain('invoke<boolean>("decision_provider_key_status", { slot: "jev_compatible" })');
    expect(effect).toContain("[who, runsAt, address, keysChanged]");
    expect(settings).toContain('runsAt === "address" && compatibleSlotHasKey ?');
    expect(settings).toContain("Remove the key saved for another server");
  });

  it("asks for jev-latest when no model name is typed, and shows OpenJev's own port", () => {
    expect(settings).toContain('placeholder="jev-latest"');
    expect(settings).toContain("Leave it empty to ask for jev-latest");
    expect(settings).toContain("Model name (optional; left empty, it asks for jev-latest)");
    expect(settings).toContain("http://127.0.0.1:8080");
    expect(settings).not.toContain("127.0.0.1:8000");
  });
});

describe("the General AI line stays current on the same page", () => {
  it("re-reads General AI when its card announces a save, without a timer or polling", () => {
    const effect = settings.slice(settings.indexOf("// General AI is set up on this same page"), settings.indexOf("function chooseRunsAt("));
    expect(AI_PROVIDER_CHANGED_EVENT).toBe("codehangar-ai-provider-changed");
    expect(AI_PROVIDER_CHANGED_EVENT).toBe(ANNOUNCED_EVENT);
    expect(effect).toContain("window.addEventListener(AI_PROVIDER_CHANGED_EVENT, refresh)");
    expect(effect).toContain("window.removeEventListener(AI_PROVIDER_CHANGED_EVENT, refresh)");
    expect(effect).toContain('invoke<{ mode: string; baseUrl: string }>("ai_provider_get")');
    // Guesses about when it may have changed are gone: only the announcement counts.
    for (const guess of ['"focus"', "visibilitychange", "pointerenter", "focusin"]) expect(effect).not.toContain(guess);
    expect(settings).not.toMatch(/setInterval\(|setTimeout\(refresh/);
  });

  it("is announced by every successful General AI save, and only then", () => {
    const aiAssist = read("AiAssist.tsx");
    const saveBlock = aiAssist.slice(aiAssist.indexOf("  const save = async () => {"), aiAssist.indexOf("  const test = async () => {"));
    expect(saveBlock.indexOf("announceAiProviderSaved();")).toBeGreaterThan(saveBlock.indexOf("await api.aiProviderSet("));
    expect(saveBlock.indexOf("announceAiProviderSaved();")).toBeLessThan(saveBlock.indexOf("} catch (err)"));
    const testAndSave = aiAssist.slice(aiAssist.indexOf("  const testAndSave = async () => {"), aiAssist.indexOf("  const saveKey = async () => {"));
    expect(testAndSave.indexOf("announceAiProviderSaved();")).toBeGreaterThan(testAndSave.indexOf("await testThenSaveProvider("));
    expect(testAndSave.indexOf("announceAiProviderSaved();")).toBeLessThan(testAndSave.indexOf("} catch (err)"));
    // The plain test saves nothing, so it announces nothing.
    const test = aiAssist.slice(aiAssist.indexOf("  const test = async () => {"), aiAssist.indexOf("  const testAndSave = async () => {"));
    expect(test).not.toContain("announceAiProviderSaved");
  });

  it("reaches a listener on the same page", () => {
    const page = new EventTarget();
    vi.stubGlobal("window", page);
    try {
      const heard = vi.fn();
      page.addEventListener(AI_PROVIDER_CHANGED_EVENT, heard);
      announceAiProviderSaved();
      page.removeEventListener(AI_PROVIDER_CHANGED_EVENT, heard);
      announceAiProviderSaved();
      expect(heard).toHaveBeenCalledTimes(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("Jev and Second opinion name themselves the same way everywhere", () => {
  it("capitalises the feature and entry names where they name their settings", () => {
    expect(settings).toContain(">Save Jev settings</button>");
    expect(settings).toContain("Couldn't load the Second opinion settings. Nothing was sent.");
    expect(settings).not.toMatch(/[Ss]ave second opinion settings|the second opinion settings/);
    expect(settings).toContain("<legend>Where Jev runs</legend>");
    expect(settings).toContain("Who answers? <select");
  });
});

describe("the Second opinion answer and request, in plain words", () => {
  it("shows no raw backend word as a next step", () => {
    expect(review).not.toContain("Suggested next step");
    expect(review).not.toContain("advice.nextAction}");
  });

  it("calls a Codex request the text that will be sent, and says what Codex adds", () => {
    expect(review).toContain('{preview.destination === "codex" ? <p className="ai-send-disclosure-raw-title">The text that will be sent</p> : <p className="ai-send-disclosure-raw-title">The exact request</p>}');
    expect(review).toContain('{preview.destination === "codex" ? <p className="muted">{CODEX_OPTION.transport}</p> : null}');
    expect(CODEX_OPTION.transport).toContain("not every technical message Codex exchanges");
    expect(review).toContain("The path to the Codex app shown below is used on this PC to start it and isn't part of the text sent.");
    expect(review).toContain("`Sends the text shown above to ${copy.name} through Codex. The answer is advice only.`");
  });

  it("keeps Codex's own output under Technical details, and says No other AI was asked once", () => {
    const failure = "Codex couldn't answer: The 'm' model requires a newer version of Codex. No other AI was asked.\nTechnical details: Codex output (last 4 KB): error: upgrade";
    expect(hasTechnicalDetails(failure)).toBe(true);
    expect(hasTechnicalDetails("Codex couldn't answer: Timed out. No other AI was asked.")).toBe(true);
    expect(hasTechnicalDetails("Jev couldn't be reached. No other AI was asked.")).toBe(false);
    const shown = presentBackendMessage(failure);
    expect(shown.headline).toBe("Codex couldn't answer.");
    expect(shown.detail).toBe("The 'm' model requires a newer version of Codex. No other AI was asked.");
    expect(`${shown.headline} ${shown.detail} ${shown.nextStep ?? ""}`).not.toContain("Codex output");
    expect(review).toContain("? <div role=\"status\"><BackendMessageDetails message={message} /></div>");
  });

  it("stops the send when the panel goes away mid-send, as Stop waiting does", () => {
    expect(review).toContain("useEffect(() => { sending.current = busy && preview !== null; }, [busy, preview]);");
    expect(review).toContain('if (sending.current && place) void invoke("decision_provider_cancel", { ...place, sendId: sendId.current }).catch(() => undefined);');
    expect(review).toContain("Stops the request to ${copy.name}. If sending hasn't started, nothing is sent. Anything already sent can't be taken back, and its answer is ignored.");
    expect(review).not.toContain("A request that already left may still finish there");
  });
});

// 24 Nov review: these ran the real save functions before the Second opinion card was
// reorganised, and had been reduced to source-text checks. They run the real code again.
function actual<T extends (...args: never[]) => unknown>(text: string, name: string, bindings: Record<string, unknown>): T {
  const source = ts.createSourceFile("Settings.tsx", text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  let declaration: ts.FunctionDeclaration | undefined;
  const visit = (node: ts.Node) => { if (ts.isFunctionDeclaration(node) && node.name?.text === name) declaration = node; ts.forEachChild(node, visit); };
  visit(source);
  if (!declaration) throw new Error(`Missing ${name}`);
  const js = ts.transpileModule(declaration.getText(source), { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
  return new Function(...Object.keys(bindings), `${js}; return ${name};`)(...Object.values(bindings)) as T;
}

function saveJevBindings(config: Record<string, unknown>, typed: { key?: string; runsAt?: string; address?: string; model?: string; offer?: string | null } = {}) {
  const runsAt = typed.runsAt ?? "address";
  const address = typed.address ?? "https://b.example.com";
  return {
    config, runsAt, address, model: typed.model ?? "", key: typed.key ?? "",
    offer: typed.offer ?? null,
    connectionReady: true, jevReady: true,
    JEV_KEY_SLOT, jevConfigToSave, sourceSavedMessage,
    invoke: vi.fn(),
    rememberDefault: vi.fn(),
    whoRef: { current: null },
    setBusy: vi.fn(), setKey: vi.fn(), setKeySaved: vi.fn(), setConfig: vi.fn(), setMessage: vi.fn(),
    setKeysChanged: vi.fn(), setDraftSource: vi.fn(), setJevSavedNonce: vi.fn()
  };
}
const saveJev = (b: ReturnType<typeof saveJevBindings>, makeDefault: boolean) =>
  actual<(makeDefault: boolean) => Promise<void>>(settings, "saveJev", b)(makeDefault);

describe("saving Jev runs the real save", () => {
  it("binds a key for another address to the address saved, trimmed", async () => {
    const b = saveJevBindings({ source: "jev", jev: null }, { key: "key-b", address: " https://b.example.com/team-b " });
    b.invoke.mockResolvedValue(undefined);
    await saveJev(b, true);
    expect(b.invoke.mock.calls.map(([command]) => command)).toEqual(["decision_provider_set", "decision_provider_key_set"]);
    expect(b.invoke.mock.calls[1]).toEqual(["decision_provider_key_set", { key: "key-b", slot: "jev_compatible", address: "https://b.example.com/team-b" }]);
    expect(b.setKey).toHaveBeenLastCalledWith("");
  });

  it("keeps the previous settings when only the key fails to save", async () => {
    const before = { source: "general", jev: { runsAt: "typesafe" } };
    const b = saveJevBindings(before, { runsAt: "openrouter", key: "or-key-000000000000" });
    b.invoke.mockResolvedValueOnce(undefined).mockRejectedValueOnce("vault refused").mockResolvedValueOnce(undefined);
    await saveJev(b, false);
    // The changed destination is put back to what it was before.
    expect(b.invoke.mock.calls[2]).toEqual(["decision_provider_set", { config: before, key: null }]);
    expect(b.setConfig).not.toHaveBeenCalled();
    expect(b.rememberDefault).not.toHaveBeenCalled();
  });

  it("Save default from the Use Jev offer makes Jev answer and answers the offer", async () => {
    const b = saveJevBindings({ source: "off", jev: null }, { runsAt: "typesafe", offer: "jev" });
    b.invoke.mockResolvedValue(undefined);
    await saveJev(b, true);
    expect(b.invoke.mock.calls.at(-1)).toEqual(["decision_provider_set", { config: { source: "jev", jev: { runsAt: "typesafe" } }, key: null }]);
    expect(b.rememberDefault).toHaveBeenCalledWith("jev");
  });

  it("Save connection only after the Use Jev offer keeps Off and stops the offer, as its note says", async () => {
    const b = saveJevBindings({ source: "off", jev: null }, { runsAt: "typesafe", offer: "jev" });
    b.invoke.mockResolvedValue(undefined);
    await saveJev(b, false);
    expect(b.invoke.mock.calls.every(([, args]) => (args as { config?: { source: string } }).config?.source !== "jev")).toBe(true);
    expect(b.rememberDefault).toHaveBeenCalledWith("off");
    expect(settings).toContain("Save connection only keeps Second opinion off and Code Hangar won't offer it again. Save default makes Jev answer.");
  });

  it("Save connection only with no offer answered leaves the offer alone", async () => {
    const b = saveJevBindings({ source: "off", jev: null }, { runsAt: "typesafe", offer: null });
    b.invoke.mockResolvedValue(undefined);
    await saveJev(b, false);
    expect(b.rememberDefault).not.toHaveBeenCalled();
  });

  it("choosing a default records it as the answer to the first-time offer (Off counts as Not now)", async () => {
    const bindings = {
      config: { source: "off", jev: { runsAt: "openrouter" } }, ai: { mode: "api", baseUrl: "https://x.example" },
      invoke: vi.fn().mockResolvedValue(undefined), rememberDefault: vi.fn(), sourceSavedMessage,
      setBusy: vi.fn(), setConfig: vi.fn(), setMessage: vi.fn(), setKey: vi.fn(), setRunsAt: vi.fn(), setAddress: vi.fn(), setModel: vi.fn(), setDraftSource: vi.fn()
    };
    const saveSource = actual<(source: string) => Promise<void>>(settings, "saveSource", bindings);
    await saveSource("general");
    expect(bindings.invoke.mock.calls[0]).toEqual(["decision_provider_set", { config: { source: "general", jev: { runsAt: "openrouter" } }, key: null }]);
    expect(bindings.rememberDefault).toHaveBeenLastCalledWith("general");
    await saveSource("off");
    expect(bindings.rememberDefault).toHaveBeenLastCalledWith("off");
    // With Off already saved, the button only stops the offer, and says so.
    expect(settings).toContain(`"Don't offer again" : "Save default"`);
  });
});

describe("the AI features overview says what Second opinion is", () => {
  // JC, 24 Nov: the other entries said what they do; this one only said it was off.
  it("explains it like General AI and Connected AI apps, then says it starts off", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
    expect(app).toContain("gives advice before you remove files: an AI reads what Code Hangar found and answers Yes, No or &ldquo;Check this yourself&rdquo;. It&apos;s off until you choose");
    expect(app).not.toContain("is off by default. Choose");
  });
});