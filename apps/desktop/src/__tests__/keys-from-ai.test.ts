// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { KEYS_FROM_AI_ANCHOR_ID, KEYS_FROM_AI_COPY, KeysFromAi, keyAnswer, keyFoundDetails, keyFoundQuestion, keyFoundReplaceConfirmation } from "../views/KeysFromAi";

const source = (file: string) => readFileSync(new URL(`../${file}`, import.meta.url), "utf8") as string;
const view = source("views/KeysFromAi.tsx");

describe("keys entered by an AI (AI Connector only)", () => {
  it("A: asks before using a key found in Windows Credential Manager, and never shows it", () => {
    expect(keyFoundQuestion({ label: "Jev at OpenRouter" })).toBe("A key for Jev at OpenRouter was found in Windows Credential Manager. Use it?");
    // Only the entry, its label and the agreed name reach the webview: never a key field.
    expect(view).toContain("export interface FoundImport { entry: string; label: string; target: string; replacesSavedKey: boolean; destination: string | null; usedNow: boolean; unavailable: string | null }");
    expect(view).toContain('invoke<string>("key_import_accept", { entry: item.entry, ...keyAnswer(item) })');
    expect(view).toContain('invoke<string>("key_import_discard", { entry: item.entry })');
    for (const label of [KEYS_FROM_AI_COPY.useKey, KEYS_FROM_AI_COPY.notNow, KEYS_FROM_AI_COPY.removeIt]) {
      expect(view).toContain(`KEYS_FROM_AI_COPY.${Object.entries(KEYS_FROM_AI_COPY).find(([, value]) => value === label)![0]}}</button>`);
    }
  });

  it("B is retired: a connected app can no longer send a key, it asks and the person types it in Windows' key window", () => {
    // request_key_save was retired on 31 Oct 2026; request_key_entry (AiKeyEntryCard) replaces it.
    for (const gone of ["key_save_requests", "key_save_request_resolve", "KeySaveRequest", "keyRequestSummary", "keyRequestConfirmation", "Keys from connected AI apps", "answerRequest"]) {
      expect(view).not.toContain(gone);
    }
    expect(Object.keys(KEYS_FROM_AI_COPY)).not.toContain("requestHeading");
    expect(source("connectorApi.ts")).not.toContain("keySaveRequests");
    expect(source("connectorApi.ts")).not.toContain('"key_save_requests"');
    expect(source("App.tsx")).not.toContain("keySaveRequests");
    expect(source("App.tsx")).not.toContain("aiKeyRequestsWaiting");
    // The replacement stays: the app asks, and the key is typed in Windows' own key window.
    expect(source("connectorApi.ts")).toContain("aiKeyEntryPrompt");
    expect(source("views/AiKeyEntryCard.tsx")).toContain("aiKeyEntryPrompt(item.requestId)");
  });

  it("K1: a key that would replace a saved one says so, and Way A then asks a second time", () => {
    const found = { label: "Jev at TypeSafe", replacesSavedKey: true, destination: null };
    expect(keyFoundDetails(found)).toBe("The key isn't shown. It's used only for Jev at TypeSafe. This replaces the key already saved for Jev at TypeSafe.");
    expect(keyFoundReplaceConfirmation(found)).toBe("Replace the key saved for Jev at TypeSafe with the one found in Windows Credential Manager? The saved key is overwritten and can't be brought back.");
    // Use this key opens the second confirmation instead of saving when it replaces a key.
    expect(view).toContain("onClick={() => item.replacesSavedKey ? setReplacing(item.entry) : void acceptFound(item)}");
    const replace = view.indexOf("{KEYS_FROM_AI_COPY.replaceKey}");
    expect(replace).toBeGreaterThan(view.indexOf("replacing === item.entry ?"));
    // The answer carries it back.
    expect(keyAnswer(found)).toEqual({ replaceConfirmed: true, destination: null });
    expect(keyFoundDetails({ ...found, replacesSavedKey: false })).not.toContain("replaces");
  });

  it("K2: a General AI key names the online service it goes to, and is blocked when General AI uses no key", () => {
    const general = { label: "General AI", replacesSavedKey: false, destination: "api.openai.com" };
    expect(keyFoundDetails(general)).toContain("It's sent only to api.openai.com, the online service General AI uses now.");
    expect(keyAnswer(general)).toEqual({ replaceConfirmed: false, destination: "api.openai.com" });
    // When the backend says why it can't be used, it is shown and the save buttons are off.
    expect(view).toContain("disabled={busy || Boolean(item.unavailable)}");
    expect(view).toContain('{item.unavailable ? <p role="note">{item.unavailable}</p> : null}');
  });

  it("K3: a General AI key can be saved while another General AI option is in use, and says where it's used", () => {
    // Product contract: "Saved for api.openai.com, used when you choose Online AI service."
    const general = { label: "General AI", replacesSavedKey: true, destination: "api.openai.com", usedNow: false };
    const saved = "Saved for api.openai.com, used when you choose Online AI service. It's sent only to api.openai.com.";
    expect(keyFoundDetails(general)).not.toContain("General AI uses now");
    expect(keyFoundDetails(general)).toContain("This replaces the key already saved for General AI.");
    expect(keyFoundDetails(general)).toContain(saved);
    expect(keyFoundReplaceConfirmation({ label: "General AI", destination: "api.openai.com", usedNow: false })).toContain(saved);
    // The answer still carries the destination the person was shown.
    expect(keyAnswer(general)).toEqual({ replaceConfirmed: true, destination: "api.openai.com" });
  });

  it("stays out of the way when nothing waits, and the generic approval list never shows a key request", () => {
    expect(renderToStaticMarkup(createElement(KeysFromAi))).toBe("");
    expect(source("connectorApi.ts")).toContain('.then((requests) => requests.filter((request) => request.kind !== "key_save"))');
    expect(source("views/DecisionProviderSettings.tsx")).toContain("<KeysFromAi anchorRef={keysAnchorRef} />");
  });

  it("can be opened on directly: Settings passes an anchor down, and the card can take the focus", () => {
    // The only change the anchor makes to the card: a ref, an id and a programmatic focus target.
    expect(KEYS_FROM_AI_ANCHOR_ID).toBe("keys-from-ai");
    expect(view).toContain('<section ref={anchorRef} id={KEYS_FROM_AI_ANCHOR_ID} tabIndex={-1} className="settings-card" aria-label="Keys from AI">');
    expect(source("views/DecisionProviderSettings.tsx")).toContain("keysAnchorRef?:");
    expect(source("App.tsx")).toContain("keysAnchorRef={learningSectionRefs.keys}");
  });
});

describe("keys found in Windows Credential Manager", () => {
  it("aren't requests from AI apps: using or dismissing one announces nothing and updates no count", () => {
    expect(view).not.toContain("dispatchEvent");
    expect(view).not.toContain("AI_REQUESTS_CHANGED_EVENT");
    expect(view).toContain('const acceptFound = (item: FoundImport) => run(() => invoke<string>("key_import_accept"');
    expect(view).toContain('onClick={() => void run(() => invoke<string>("key_import_discard", { entry: item.entry }))}');
    // The card reads again when the window comes back to the front.
    expect(view).toContain('window.addEventListener("focus", again);');
    expect(view).toContain('return () => window.removeEventListener("focus", again);');
  });
});

describe("a key an app asks for, while AI assistance is open", () => {
  it("shows up without leaving the page: the app's request check tells the key-entry card and the request list", () => {
    const app = source("App.tsx");
    const settings = source("views/SettingsView.tsx");
    expect(app).toContain("if (fresh.length > 0) {\n          announcing = true;\n          try {\n            window.dispatchEvent(new Event(AI_REQUESTS_CHANGED_EVENT));");
    expect(source("views/AiKeyEntryCard.tsx")).toContain("window.addEventListener(AI_REQUESTS_CHANGED_EVENT, again);");
    expect(settings).toContain("window.addEventListener(AI_REQUESTS_CHANGED_EVENT, again);");
    // The switch that lets apps ask says they can ask you to type a key, before it is turned on.
    expect(settings).toContain("An app can also ask you to type an AI key: Windows' own key window opens, and the app never sees the key.");
    expect(settings).not.toContain("save an AI key for Code Hangar");
    // AI tools as clients (v3): changes run without a question each time; moves, deletes,
    // deleting Code Hangar's own data and private files still wait for the person.
    expect(settings).toContain("Moving or deleting files, deleting Code Hangar's own data and reading private files still wait for your yes");
  });
});
