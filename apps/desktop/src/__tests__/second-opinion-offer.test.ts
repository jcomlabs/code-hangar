// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { CONNECTOR_LEARNING_TUTORIALS } from "../views/ConnectorLearningCenter";
import { AI_SOURCE_OPTION } from "../views/aiOptionCopy";
import { learningDestinationName } from "../views/LearningCenter";
import {
  readSecondOpinionOffer,
  rememberSecondOpinionOffer,
  SECOND_OPINION_DECISIONS,
  SECOND_OPINION_OFFER_COPY,
  SECOND_OPINION_OFFER_STORAGE_KEY,
  runSecondOpinionSetup,
  SECOND_OPINION_CLOSE_AND_SET_UP_HELP,
  secondOpinionCloseAndSetUpLabel,
  secondOpinionFinishSetup,
  secondOpinionOfferView,
  secondOpinionSetUpLater,
  secondOpinionSetUpWhenDone,
  secondOpinionSetupRoute
} from "../views/secondOpinionOffer";

const source = (file: string) => readFileSync(new URL(`../${file}`, import.meta.url), "utf8") as string;
const review = source("views/DecisionProviderReview.tsx");
const settings = source("views/DecisionProviderSettings.tsx");

it("native setup errors lead to the same service-specific controls as the settings panel", () => {
  const native = source("../../../crates/hangar-ai/src/decision.rs").split("#[cfg(test)]")[0];
  for (const [name, place, field] of [["NO_JEV_KEY", "TypeSafe", "TypeSafe key"], ["NO_OPENROUTER_KEY", "OpenRouter", "OpenRouter key for Jev"]]) {
    const message = native.split(`const ${name}: &str = "`)[1]?.split('";')[0];
    for (const label of ["Settings › AI assistance › Second opinion", "Who answers?", "Where Jev runs", place, field]) {
      expect(message).toContain(label);
    }
    expect(settings).toContain(field + " <input");
  }
  const imports = source("../../../crates/hangar-api/src/key_requests.rs").split("#[cfg(test)]")[0];
  expect(imports).toContain("Settings › AI assistance › Set up Explain with AI");
  expect(imports).toContain(AI_SOURCE_OPTION.api);
});

function memoryStore() {
  const values = new Map<string, string>();
  return {
    values,
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => { values.set(key, value); },
    removeItem: (key: string) => { values.delete(key); }
  };
}

describe("Second opinion: the first-time offer (owner decision of 25 Sep)", () => {
  it("asks once at each removal decision, never at the cleanup check", () => {
    // Delete when a link keeps every file is Delete too .
    expect([...SECOND_OPINION_DECISIONS]).toEqual(["reviewDelete", "reviewDeleteLinks", "reviewMove", "recoveryDelete", "appListRemoval"]);
    for (const place of SECOND_OPINION_DECISIONS) {
      expect(secondOpinionOfferView(place, null, { jev: false, general: false })).toEqual({ kind: "offer" });
    }
    expect(secondOpinionOfferView("cleanupCheck", null, { jev: true, general: true })).toEqual({ kind: "off-card" });
  });

  it("remembers the answer: Not now never asks again, a chosen entry is set up or used", () => {
    expect(secondOpinionOfferView("reviewDelete", "not-now", { jev: true, general: true })).toEqual({ kind: "quiet" });
    expect(secondOpinionOfferView("reviewMove", "jev", { jev: false, general: true })).toEqual({ kind: "finish-setup", entry: "jev" });
    expect(secondOpinionOfferView("reviewMove", "jev", { jev: true, general: false })).toEqual({ kind: "apply", entry: "jev" });
    expect(secondOpinionOfferView("appListRemoval", "general", { jev: true, general: false })).toEqual({ kind: "finish-setup", entry: "general" });
    expect(secondOpinionOfferView("recoveryDelete", "general", { jev: false, general: true })).toEqual({ kind: "apply", entry: "general" });
  });

  it("keeps the answer on this PC and can forget it, and survives storage that throws", () => {
    const store = memoryStore();
    expect(readSecondOpinionOffer(store)).toBeNull();
    rememberSecondOpinionOffer("not-now", store);
    expect(store.values.get(SECOND_OPINION_OFFER_STORAGE_KEY)).toBe("not-now");
    expect(readSecondOpinionOffer(store)).toBe("not-now");
    rememberSecondOpinionOffer(null, store);
    expect(readSecondOpinionOffer(store)).toBeNull();
    store.values.set(SECOND_OPINION_OFFER_STORAGE_KEY, "something-else");
    expect(readSecondOpinionOffer(store)).toBeNull();
    const broken = { getItem: () => { throw new Error("blocked"); }, setItem: () => { throw new Error("blocked"); }, removeItem: () => { throw new Error("blocked"); } };
    expect(readSecondOpinionOffer(broken)).toBeNull();
    expect(() => rememberSecondOpinionOffer("jev", broken)).not.toThrow();
  });

  it("uses the owner's words and three plain buttons", () => {
    expect(SECOND_OPINION_OFFER_COPY.question).toBe("Want a second opinion before removing files? It's advice only.");
    expect([SECOND_OPINION_OFFER_COPY.useJev, SECOND_OPINION_OFFER_COPY.useGeneral, SECOND_OPINION_OFFER_COPY.notNow]).toEqual(["Use Jev", "Use General AI", "Not now"]);
    expect(secondOpinionFinishSetup("jev")).toContain("Settings › AI assistance › Second opinion, choose Jev to see Where Jev runs");
    expect(secondOpinionFinishSetup("general")).toContain("Settings › AI assistance › Set up Explain with AI");
    for (const text of [SECOND_OPINION_OFFER_COPY.detail, SECOND_OPINION_OFFER_COPY.notNowHelp]) {
      expect(text).not.toMatch(/ChatGPT|OpenAI|provider/);
    }
    for (const button of ["useJev", "useGeneral", "notNow"]) {
      expect(review).toContain(`{SECOND_OPINION_OFFER_COPY.${button}}</button>`);
    }
    // Settings can bring the question back after Not now.
    expect(settings).toContain("{SECOND_OPINION_OFFER_COPY.askAgain}</button>");
    expect(settings).toContain('source === "off" ? "not-now" : source');
  });

  it("never touches the removal: an answer only saves the default entry or opens its setup", () => {
    const start = review.indexOf("async function answerOffer(");
    const body = review.slice(start, review.indexOf("\n  }\n", start));
    expect(start).toBeGreaterThan(0);
    const commands = [...body.matchAll(/invoke(?:<[^>]+>)?\("([a-z_]+)"/g)].map((match) => match[1]);
    expect(commands).toEqual(["decision_provider_set"]);
    expect(body).toContain("key: null");
    // Choosing an entry that isn't set up only shows where to set it up: it never opens
    // Settings on its own (inside Delete that changed the page behind the open dialog).
    expect(body).not.toContain("requestAiSetup");
    expect(body).toContain('setOfferView({ kind: "finish-setup", entry: choice });');
    // The saved default carries Jev's saved settings unchanged.
    expect(body).toContain("const next = { source: choice, jev: config?.jev ?? null };");
  });

  it("the guide shows both ways and the first-time question, quoting real labels", () => {
    const guide = CONNECTOR_LEARNING_TUTORIALS.find((tutorial) => tutorial.id === "ai-cleanup")!;
    const ids = guide.steps.map((step) => step.id);
    expect(ids.slice(0, 5)).toEqual(["cleanup-check", "ask-jev", "first-offer", "way-jev", "way-general"]);
    const text = (id: string) => guide.steps.find((step) => step.id === id)!.body;
    expect(text("first-offer")).toContain(SECOND_OPINION_OFFER_COPY.question);
    for (const label of [SECOND_OPINION_OFFER_COPY.useJev, SECOND_OPINION_OFFER_COPY.useGeneral, SECOND_OPINION_OFFER_COPY.notNow, SECOND_OPINION_OFFER_COPY.askAgain]) {
      expect(text("first-offer")).toContain(label);
    }
    for (const label of ["Who answers?", "Where Jev runs", "Save default", "Answered by Jev · jev-1.13.0"]) {
      expect(text("way-jev")).toContain(label);
    }
    expect(settings).toContain("Where Jev runs");
    expect(guide.steps.find((step) => step.id === "way-jev")?.destination).toEqual({ kind: "settings", view: "connector", section: "second-opinion" });
    expect(learningDestinationName(guide.steps.find((step) => step.id === "way-jev")!.destination!)).toBe("Settings › AI assistance › Second opinion");
    expect(settings).toContain("Save default");
    expect(text("way-jev")).toContain("only ever used for Jev, never for General AI");
    expect(text("way-general")).toContain("choose General AI under Who answers?");
    expect(guide.steps.find((step) => step.id === "way-general")?.destination).toEqual({ kind: "settings", view: "connector", section: "provider" });
    expect(settings).toContain("Who answers?");
    expect(review).toContain('setupButton("second-opinion", "Set up Second opinion"');
    expect(text("way-general")).toContain("Jev never uses it");
  });
});

// QA build g: inside the Delete dialog, Use Jev (with Jev not set up) opened Settings on the page
// behind the open dialog, where the person couldn't reach it. Now nothing leaves the dialog on its
// own: the card says where to set it up, and its button closes the dialog first, by name.
describe("Second opinion never opens Settings behind an open dialog", () => {
  it("routes a Set up button by where it is", () => {
    expect(secondOpinionSetupRoute(false, false)).toBe("open");
    expect(secondOpinionSetupRoute(false, true)).toBe("open");
    expect(secondOpinionSetupRoute(true, true)).toBe("close-then-open");
    expect(secondOpinionSetupRoute(true, false)).toBe("stay");
  });

  it("closes the dialog before opening Settings, and stays put when it can't close it", () => {
    const calls: string[] = [];
    const actions = { closeDialog: () => { calls.push("close"); return true; }, openSetup: () => { calls.push("open"); } };
    expect(runSecondOpinionSetup("close-then-open", "jev", actions)).toBeNull();
    expect(calls).toEqual(["close", "open"]);

    calls.length = 0;
    expect(runSecondOpinionSetup("open", "jev", actions)).toBeNull();
    expect(calls).toEqual(["open"]);

    calls.length = 0;
    const line = runSecondOpinionSetup("stay", "jev", actions);
    expect(calls).toEqual([]);
    expect(line).toBe("When you're done here, open Settings › AI assistance › Second opinion. Choose Jev under Who answers? to see its connection settings. Nothing was sent.");
    expect(runSecondOpinionSetup("stay", "second-opinion", actions)).not.toContain("Choose Jev");
    expect(runSecondOpinionSetup("close-then-open", "provider", { closeDialog: null, openSetup: () => { calls.push("open"); } }))
      .toBe(secondOpinionSetUpWhenDone("provider"));
    expect(calls).toEqual([]);
    // Round 3 F13: the dialog can't close while a delete runs, so Settings never opens behind it.
    const stuck = { closeDialog: () => { calls.push("close"); return false; }, openSetup: () => { calls.push("open"); } };
    expect(runSecondOpinionSetup("close-then-open", "jev", stuck)).toBe(secondOpinionSetUpWhenDone("jev"));
    expect(calls).toEqual(["close"]);
  });

  it("names the close on the button and in the card", () => {
    expect(secondOpinionCloseAndSetUpLabel("Set up Jev")).toBe("Close this and set up Jev");
    expect(secondOpinionCloseAndSetUpLabel("Set up a second opinion")).toBe("Close this and set up a second opinion");
    expect(SECOND_OPINION_CLOSE_AND_SET_UP_HELP).toContain("Nothing is removed");
    expect(secondOpinionSetUpLater("jev")).toContain("Settings › AI assistance › Second opinion. Choose Jev under Who answers?");
    expect(secondOpinionSetUpLater("general")).toContain("Settings › AI assistance › Set up Explain with AI.");
    for (const help of [SECOND_OPINION_OFFER_COPY.useJevHelp, SECOND_OPINION_OFFER_COPY.useGeneralHelp]) {
      expect(help).not.toMatch(/this opens/);
      expect(help).toContain("You stay here");
    }
  });

  it("opens Settings only from the one Set up handler, and every modal host hands over its close", () => {
    const calls = [...review.matchAll(/requestAiSetup\(/g)];
    expect(calls).toHaveLength(1);
    const handler = review.slice(review.indexOf("function setUp("), review.indexOf("function setupButton("));
    expect(handler).toContain("openSetup: () => requestAiSetup(section)");
    expect(handler).toContain('closest(\'[aria-modal="true"]\')');
    expect(review).toContain("const closeDialog = useContext(DialogCloseContext);");
    expect(review).not.toMatch(/onClick=\{\(\) => requestAiSetup/);
    const hosts: Array<[string, string]> = [
      ["views/DeleteFilesDialog.tsx", "<DialogCloseContext.Provider value={closeIfIdle}>{slotContent}</DialogCloseContext.Provider>"],
      ["views/FinalRemoveReviewDialog.tsx", "<DialogCloseContext.Provider value={closeFromSlot}>{slotContent}</DialogCloseContext.Provider>"],
      ["views/RemoveProjectDialog.tsx", "<DialogCloseContext.Provider value={closeFromSlot}>{slotContent}</DialogCloseContext.Provider>"]
    ];
    for (const [file, provider] of hosts) expect(source(file)).toContain(provider);
    // Delete closes only when idle (never mid-delete); Delete permanently only when Cancel could.
    // Each says whether it closed, so Settings opens only after a real close.
    expect(source("views/DeleteFilesDialog.tsx")).toMatch(/const closeIfIdle = useCallback\(\(\) => \{\s*if \(runningRef\.current\) return false;\s*onClose\(null\);\s*return true;/);
    expect(source("views/FinalRemoveReviewDialog.tsx")).toContain("const closeFromSlot = () => { if (!canCancel) return false; onCancel(); return true; };");
    expect(source("views/RemoveProjectDialog.tsx")).toContain("const closeFromSlot = () => { onCancel(); return true; };");
    // The slot is hidden while Delete permanently runs, as in Delete.
    expect(source("views/FinalRemoveReviewDialog.tsx")).toContain("{!busy && deleteCount > 0 && slotHasContent(slotContent) ? (");
  });
});
