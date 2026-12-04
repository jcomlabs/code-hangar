// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import type { GeneralAiOptionsView } from "../types";
import { draftsFromSavedOptions, providerKeyOrigin, retainProviderKey, switchProviderDraft } from "../views/AiAssist";
import { generalAiOptionReady, generalAiOptionSummary, generalKeyState, keySavedForNote } from "../views/GeneralAiOptions";

// Product contract: General AI's three
// options keep their own settings side by side, the person switches the one in use with one
// click without typing a key or address again, and the online service's key stays saved, tied to
// the service it was saved for, while another option is in use.
const source = (file: string) => readFileSync(new URL(`../${file}`, import.meta.url), "utf8") as string;
const card = source("views/AiAssist.tsx").split("export const AiAssistKeyCard =")[1];

function view(patch: Partial<GeneralAiOptionsView> = {}): GeneralAiOptionsView {
  return {
    active: "codex",
    local: { baseUrl: "http://127.0.0.1:11434/v1", model: "qwen2.5-coder", format: "chat_completions" },
    online: { baseUrl: "https://api.openai.com/v1", model: "gpt-5.6", format: "chat_completions" },
    codex: { baseUrl: "C:\\Tools\\codex.exe", model: "", format: "codex_oauth" },
    onlineHost: "api.openai.com",
    key: { saved: true, savedFor: "api.openai.com", forOnlineService: true },
    ...patch
  };
}

describe("General AI options side by side", () => {
  it("shows each option's saved details and offers one click for the ones set up", () => {
    const saved = view();
    expect(generalAiOptionSummary(saved, "local")).toBe("127.0.0.1:11434 · qwen2.5-coder");
    expect(generalAiOptionSummary(saved, "api")).toBe("api.openai.com · gpt-5.6 · key saved");
    expect(generalAiOptionSummary(saved, "codex")).toBe("Codex app · the model set in Codex");
    const noKey = view({ key: { saved: true, savedFor: "openrouter.ai", forOnlineService: false } });
    expect(generalAiOptionSummary(noKey, "api")).toBe("api.openai.com · gpt-5.6 · no key for it yet");
    const empty = view({ local: { baseUrl: "", model: "", format: "" } });
    expect(generalAiOptionReady(empty, "local")).toBe(false);
    expect(generalAiOptionSummary(empty, "local")).toBe("Not set up yet");
    // The one-click switch uses the saved details; nothing is typed and nothing is sent.
    expect(card).toContain("const said = await api.aiGeneralOptionUse(mode);");
    expect(card).toContain("<GeneralAiOptionSwitch view={options} busy={busy} onUse={(mode) => void switchToOption(mode)} />");
    const switcher = source("views/GeneralAiOptions.tsx");
    expect(switcher).toContain("disabled={busy || !ready}");
    expect(switcher).toContain("Nothing is typed again and nothing is sent.");
  });

  it("fills the other options from what is saved, so choosing one shows its details, never another's", () => {
    const drafts = draftsFromSavedOptions(view());
    expect(drafts.codex).toBeUndefined();
    const toOnline = switchProviderDraft(drafts, { mode: "codex", baseUrl: "C:\\Tools\\codex.exe", model: "", format: "codex_oauth" }, "api");
    expect(toOnline.next).toEqual({ mode: "api", baseUrl: "https://api.openai.com/v1", model: "gpt-5.6", format: "chat_completions" });
    const toLocal = switchProviderDraft(toOnline.drafts, toOnline.next, "local");
    expect(toLocal.next.baseUrl).toBe("http://127.0.0.1:11434/v1");
    // Not set up: empty fields, never a copy of another option.
    const fresh = draftsFromSavedOptions(view({ active: "off", local: { baseUrl: "", model: "", format: "" } }));
    expect(fresh.local).toBeUndefined();
    expect(fresh.api?.baseUrl).toBe("https://api.openai.com/v1");
  });

  it("says a key saved while another option is in use is used when the online service is chosen", () => {
    expect(keySavedForNote("api.openai.com", false)).toBe("Saved for api.openai.com, used when you choose Online AI service.");
    expect(keySavedForNote("api.openai.com", true)).toBe("Saved for api.openai.com.");
    expect(generalKeyState(view(), "https://api.openai.com/v1")).toEqual({
      pill: "Saved",
      note: "Saved for api.openai.com, used when you choose Online AI service.",
      canUseSavedKeyFor: null,
      replaces: null
    });
    // Saved with the address on screen, whichever option is in use.
    expect(card).toContain("await api.aiKeySet(keyValue.trim(), config.baseUrl.trim(), replaceConfirmed)");
    expect(card).not.toContain("setKeyStatus(");
  });

  it("keeps a typed key only for the same online origin, across edits, presets and saved options", () => {
    const original = { mode: "api" as const, baseUrl: "https://First.example.invalid/v1" };
    const draft = { origin: providerKeyOrigin(original), value: "in-memory-fixture" };
    expect(retainProviderKey(draft, { ...original, baseUrl: "https://first.example.invalid:443/other" })).toBe(draft);
    for (const address of ["https://second.example.invalid", "https://first.example.invalid:8443", "http://first.example.invalid", "incomplete", "data:text/plain,test"]) {
      expect(retainProviderKey(draft, { ...original, baseUrl: address })).toBeNull();
    }
    for (const mode of ["local", "off", "codex"] as const) expect(retainProviderKey(draft, { ...original, mode })).toBeNull();
    expect(retainProviderKey({ origin: null, value: "unbound-fixture" }, original)).toBeNull();
    expect(card).toContain("selectConfig({ ...config, ...patch })");
    expect(card).toContain("selectConfig(active)");
    expect(card).toContain("setPendingKey((draft) => retainProviderKey(draft, next))");
    expect(card).toContain("pendingKey.origin === keyOrigin");
  });

  it("never sends a key to a new service without the person typing it or confirming twice", () => {
    // The online address was changed to another service: the key saved for the old one isn't sent.
    const moved = view({ active: "api", onlineHost: "openrouter.ai", online: { baseUrl: "https://openrouter.ai/api/v1", model: "m", format: "chat_completions" }, key: { saved: true, savedFor: "api.openai.com", forOnlineService: false } });
    const state = generalKeyState(moved, "https://openrouter.ai/api/v1");
    expect(state.pill).toBe("Not for this service");
    expect(state.note).toBe("Keys are saved for api.openai.com, so none is sent to openrouter.ai. Type the key for openrouter.ai, or use the last saved key for it if it's that service's key. Each service keeps its own key: saving one for openrouter.ai keeps the others.");
    expect(state.canUseSavedKeyFor).toBe("openrouter.ai");
    // A list of keys (owner, 15 Oct 2026): typing a key for openrouter.ai keeps the api.openai.com
    // key, so there is nothing to replace. A key saved without a service still asks first.
    expect(state.replaces).toBeNull();
    const saveKey = card.slice(card.indexOf("const saveKey = async"), card.indexOf("const clearKey = async"));
    expect(saveKey.indexOf("if (replaces && !replaceConfirmed)")).toBeGreaterThan(-1);
    expect(saveKey.indexOf("if (replaces && !replaceConfirmed)")).toBeLessThan(saveKey.indexOf("api.aiKeySet("));
    expect(card).toContain("onClick={() => void saveKey(false)}");
    expect(card).toContain("onClick={() => void saveKey(true)}");
    expect(generalKeyState(moved, "https://api.openai.com/v1").replaces).toBeNull();
    // A new address typed but not saved yet: only typing the key, nothing to confirm.
    const typed = generalKeyState(view({ active: "api" }), "https://api.anthropic.com");
    expect(typed.pill).toBe("Not for this service");
    expect(typed.canUseSavedKeyFor).toBeNull();
    // A key an earlier version saved without its service.
    const unbound = generalKeyState({ ...moved, key: { saved: true, savedFor: null, forOnlineService: false } }, "https://openrouter.ai/api/v1");
    expect(unbound.note).toContain("A key is saved, but Code Hangar doesn't know which service it's for, so it isn't sent to openrouter.ai.");
    // Two steps, and the backend is told which service the person was shown.
    expect(card).toContain("onClick={() => setConfirmKeyFor(savedKeyTarget)}");
    expect(card).toContain("await api.aiKeyUseForOnline(host)");
    expect(card.indexOf("Yes, use it for {savedKeyTarget}")).toBeGreaterThan(card.indexOf("confirmKeyFor === savedKeyTarget ?"));
    expect(generalKeyState(view({ key: { saved: false, savedFor: null, forOnlineService: false } }), "https://api.openai.com/v1").pill).toBe("Needed");
  });

  it("keeps the commands to the AI Connector build", () => {
    const edition = readFileSync(new URL("../../../../scripts/check-frontend-edition.mjs", import.meta.url), "utf8") as string;
    for (const command of ["ai_general_options_get", "ai_general_option_use", "ai_key_use_for_online"]) {
      expect(edition).toContain(`"${command}"`);
      expect(source("connectorApi.ts")).toContain(`"${command}"`);
    }
  });

  it("shows the scope of the command that clears every General AI key", () => {
    expect(card).toMatch(/onClick=\{\(\) => void clearKey\(\)\}[^>]*>Remove all General AI keys<\/button>/);
    expect(card).toContain('options?.key.savedHosts?.join(", ")');
    expect(card).not.toContain("Only one key is kept");
  });
});
