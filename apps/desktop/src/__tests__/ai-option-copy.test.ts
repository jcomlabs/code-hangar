// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { AI_SOURCE_OPTION, CODEX_OPTION } from "../views/aiOptionCopy";
import { aiRequestDestination, aiSendButtonLabel, aiSendNote, aiTransportSummary } from "../views/AiRequestSummary";
import { rewriteDestinationNote } from "../views/RewriteDialog";
import { describeJevRequest, secondOpinionAnsweredBy, secondOpinionDestination, secondOpinionHeadline } from "../views/DecisionProviderReview";
import { explainAiDestination, JEV_OPENROUTER_KEY_NOTE, JEV_RUNS_AT_COPY } from "../views/DecisionProviderSettings";
import { CONNECTOR_LEARNING_TUTORIALS } from "../views/ConnectorLearningCenter";
import type { AiProviderConfig, AiProviderMode } from "../types";

// Owner decision (2026-09-24, the product contract): ChatGPT and OpenAI must not appear
// in the prose of the AI Connector screens as if they were built in. They may appear only in
// the label of the option that uses them, in the lines shown while that option is selected
// (all kept in views/aiOptionCopy.ts), in the quick-fill preset data, and where the text names
// the person's own installed AI apps side by side.
const source = (file: string) => readFileSync(new URL(`../${file}`, import.meta.url), "utf8") as string;
const viewFiles = (readdirSync(new URL("../views/", import.meta.url)) as string[])
  .filter((name) => /^(Ai.*|Decision.*|ConnectorLearningCenter|ConnectorGuidedTour|RewriteDialog|RecapAiLayer|ProjectAiSummary)\.tsx?$/.test(name))
  .map((name) => `views/${name}`);
const AI_PROSE_FILES = [...viewFiles, "aiTasks.ts", "aiModelSuggestions.ts", "BeginnerHelp.tsx"];
// Sentences that name services as peers, never as built in: the person's installed AI apps
// (connected AI apps), and the owner-approved tour example (tour review, 24 Sep) that names a
// local service and an online one side by side. Each one lists more than one.
const INSTALLED_APP_SENTENCES = [
  "find Claude, Cursor, ChatGPT or another app in the list"
];
const SERVICE_NAMES = /ChatGPT|OpenAI/g;

function withoutAllowedContexts(file: string, text: string): string {
  let rest = text;
  if (file === "views/AiAssist.tsx") {
    // Quick-fill presets are data: each one is an option the person picks.
    const start = rest.indexOf("const PRESETS: Preset[] = [");
    const end = rest.indexOf("];", start);
    expect(start, "the preset list moved").toBeGreaterThan(-1);
    rest = rest.slice(0, start) + rest.slice(end);
  }
  for (const sentence of INSTALLED_APP_SENTENCES) rest = rest.replaceAll(sentence, "");
  // Comments are not shown to anyone.
  return rest.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:"'`])\/\/.*$/gm, "$1");
}

describe("no AI service reads as built into the AI Connector", () => {
  it("scans the AI screens it is meant to scan", () => {
    for (const file of ["views/AiAssist.tsx", "views/AiRequestSummary.tsx", "views/DecisionProviderReview.tsx", "views/DecisionProviderSettings.tsx", "views/ConnectorLearningCenter.tsx", "views/ConnectorGuidedTour.tsx", "views/RewriteDialog.tsx", "views/RecapAiLayer.tsx", "views/ProjectAiSummary.tsx"]) {
      expect(AI_PROSE_FILES).toContain(file);
    }
  });

  it("names ChatGPT and OpenAI only in option labels, option-derived lines, presets and installed-app lists", () => {
    for (const file of AI_PROSE_FILES) {
      if (file === "views/aiOptionCopy.ts") continue;
      const leftovers = withoutAllowedContexts(file, source(file)).match(SERVICE_NAMES) ?? [];
      expect(leftovers, `${file} names a service in its own prose`).toEqual([]);
    }
    for (const sentence of INSTALLED_APP_SENTENCES) {
      expect(AI_PROSE_FILES.some((file) => source(file).includes(sentence)), sentence).toBe(true);
    }
  });

  it("offers the four answer sources side by side, naming ChatGPT only in its own option", () => {
    expect(Object.keys(AI_SOURCE_OPTION)).toEqual(["off", "local", "api", "codex"]);
    expect(AI_SOURCE_OPTION.local).toContain("Ollama, LM Studio, vLLM");
    expect(AI_SOURCE_OPTION.api).toContain("your API key");
    expect(AI_SOURCE_OPTION.codex).toBe("ChatGPT sign-in through the Codex app");
    for (const mode of ["off", "local", "api"] as const) expect(AI_SOURCE_OPTION[mode]).not.toMatch(SERVICE_NAMES);
    const assist = source("views/AiAssist.tsx");
    const select = assist.slice(assist.indexOf('<select\n            id="ai-mode"'), assist.indexOf("</select>", assist.indexOf('id="ai-mode"')));
    expect(select.match(/<option /g)).toHaveLength(4);
    // The presets stay data: local servers and online services side by side.
    for (const preset of ["Ollama", "LM Studio", "vLLM", "OpenRouter", "OpenAI · GPT-5.6", "Anthropic"]) {
      expect(assist).toContain(`label: "${preset}"`);
    }
  });

  it("says where Codex sends text only while the Codex option is the one in use", () => {
    const others = ["local", "api"] as const;
    expect(aiRequestDestination("codex", "codex://app-server/turn/start")).toBe(CODEX_OPTION.destination);
    expect(aiSendButtonLabel("codex")).toBe(CODEX_OPTION.sendButton);
    expect(aiSendNote("codex")).toBe(CODEX_OPTION.sendNote);
    expect(aiTransportSummary({ mode: "codex", fallbackRequestBody: null })).toBe(CODEX_OPTION.transport);
    // Honest about the destination when that option is picked.
    for (const line of [CODEX_OPTION.destination, CODEX_OPTION.sendButton, CODEX_OPTION.sendNote, CODEX_OPTION.transport, CODEX_OPTION.guideGoesTo]) {
      expect(line).toContain("OpenAI");
    }
    for (const mode of others) {
      expect(aiRequestDestination(mode, "https://ai.example.test/v1/chat/completions")).not.toMatch(SERVICE_NAMES);
      expect(aiSendButtonLabel(mode)).not.toMatch(SERVICE_NAMES);
      expect(aiSendNote(mode)).not.toMatch(SERVICE_NAMES);
      expect(aiTransportSummary({ mode, fallbackRequestBody: null })).not.toMatch(SERVICE_NAMES);
    }
    const config = (mode: AiProviderMode): AiProviderConfig => ({ mode, baseUrl: "https://ai.example.test/v1", model: "m", format: "chat_completions" });
    expect(rewriteDestinationNote(config("codex"))).toContain("OpenAI");
    for (const mode of [...others, "off" as const]) expect(rewriteDestinationNote(config(mode))).not.toMatch(SERVICE_NAMES);
    expect(explainAiDestination({ mode: "codex", baseUrl: "C:\\codex.exe" })).toContain(CODEX_OPTION.destination);
    expect(explainAiDestination({ mode: "api", baseUrl: "https://ai.example.test/v1" })).toBe("General AI sends the findings to ai.example.test over the internet, with General AI's own key.");
    expect(explainAiDestination({ mode: "local", baseUrl: "http://127.0.0.1:11434/v1" })).toContain("Stays on this PC.");
    expect(explainAiDestination({ mode: "off", baseUrl: "" })).toContain("isn't set up yet");
  });
});

describe("Second opinion: two AI entries, Jev and General AI", () => {
  it("shows who answered before the answer", () => {
    expect(secondOpinionHeadline({ answeredBy: "Jev", choice: "no" })).toBe("Jev: No, keep it and look closer");
    expect(secondOpinionHeadline({ answeredBy: "Jev-compatible (127.0.0.1:8000)", choice: "needs_user_review" })).toBe("Jev-compatible (127.0.0.1:8000): Check this yourself");
    expect(secondOpinionHeadline({ answeredBy: "Your AI (Codex)", choice: "yes" })).toBe("Your AI (Codex): Yes, removing this looks supported (advice only)");
  });

  it("shows which Jev version answered, so a newer Jev names itself", () => {
    expect(secondOpinionAnsweredBy({ answeredBy: "Jev", model: "jev-1.13.0" })).toBe("Answered by Jev · jev-1.13.0");
    expect(secondOpinionAnsweredBy({ answeredBy: "Jev", model: "typesafe/jev-1.14" })).toBe("Answered by Jev · typesafe/jev-1.14");
    // The dated revision OpenRouter answered with on 25 Sep, shown as is.
    expect(secondOpinionAnsweredBy({ answeredBy: "Jev", model: "typesafe/jev-1.13-20260917" })).toBe("Answered by Jev · typesafe/jev-1.13-20260917");
    expect(secondOpinionAnsweredBy({ answeredBy: "", model: "" }, "Jev")).toBe("Answered by Jev");
    expect(source("views/DecisionProviderReview.tsx")).toContain("{secondOpinionAnsweredBy(advice, copy.name)}");
  });

  it("says where each source's request goes, from the destination bound into the preview", () => {
    expect(secondOpinionDestination({ destination: "typesafe", url: "https://api.typesafe.ai/v1/systemone" })).toBe("Goes to TypeSafe over the internet (https://api.typesafe.ai/v1/systemone).");
    expect(secondOpinionDestination({ destination: "this_pc", url: "http://127.0.0.1:8000/v1/systemone" })).toBe("Goes to 127.0.0.1:8000 on this PC (http://127.0.0.1:8000/v1/systemone). Stays on this PC.");
    expect(secondOpinionDestination({ destination: "internet", url: "https://jev.example.com/v1/systemone" })).toBe("Goes to jev.example.com over the internet (https://jev.example.com/v1/systemone).");
    expect(secondOpinionDestination({ destination: "codex", url: "codex://app-server/turn/start" })).toBe(`Goes to ${CODEX_OPTION.destination}.`);
  });

  it("counts the findings in a request built for your AI as well as for Jev", () => {
    const state = JSON.stringify({ facts: [{}, {}], limitations: [], blockers: ["Protected"] });
    const chat = JSON.stringify({ model: "m", messages: [{ role: "system", content: "rules" }, { role: "user", content: `Question: …\n\nFindings (JSON):\n${state}` }] });
    expect(describeJevRequest(chat)).toBe("2 findings from this cleanup check (file and folder names, kinds and sizes), 0 limits and 1 warning. No full paths and no file contents.");
    const codex = JSON.stringify({ executable: "codex.exe", instructions: "rules", input: `Findings (JSON):\n${state}` });
    expect(describeJevRequest(codex)).toContain("2 findings");
  });

  it("teaches the two entries and the same safeguards in the cleanup guide", () => {
    const cleanup = CONNECTOR_LEARNING_TUTORIALS.find((tutorial) => tutorial.id === "ai-cleanup")!;
    const step = cleanup.steps.find((item) => item.id === "ask-jev")!;
    for (const phrase of ["Settings › AI assistance › Second opinion", "Who answers? choose Off, Jev or General AI", "you can pick the other one each time you ask", "See exactly what will be sent", "an AI answer is advice only and cannot pass the hold", "make that local choice yourself and still confirm the action"]) {
      expect(step.body).toContain(phrase);
    }
    const settings = source("views/DecisionProviderSettings.tsx");
    const review = source("views/DecisionProviderReview.tsx");
    // A word explained on hover (<Term>) still reads as the same sentence.
    for (const copy of [settings, review].map((text) => text.replace(/<Term help=\{[^}]+\}>([^<]*)<\/Term>/g, "$1"))) {
      expect(copy).toContain("It never moves or deletes files or completes the final confirmation");
      expect(copy).toContain("For a link hold, an AI answer is advice only and cannot pass the hold");
      expect(copy).toContain("make that local choice yourself and still confirm the action");
    }
    // Two AI entries : Second opinion asks Off, Jev or General AI, and
    // Jev runs at TypeSafe, at OpenRouter or at another address.
    for (const option of ['<option value="off">Off (nothing is sent)</option>', '<option value="jev">Jev</option>', '<option value="general">General AI</option>']) {
      expect(settings).toContain(option);
    }
    expect(JEV_RUNS_AT_COPY.typesafe.detail).toBe("Sends to TypeSafe over the internet (api.typesafe.ai) and asks for the latest Jev. Needs your TypeSafe key.");
    expect(JEV_RUNS_AT_COPY.openrouter.detail).toBe("Sends to OpenRouter over the internet, which passes it to TypeSafe's latest Jev. Needs an OpenRouter key saved for Jev; it's only ever used for Jev.");
    // Keys never cross entries , said plainly where each key is typed.
    expect(JEV_OPENROUTER_KEY_NOTE).toContain("only ever used for Jev, never for General AI");
    expect(settings).toContain("{JEV_OPENROUTER_KEY_NOTE}");
    expect(source("views/AiAssist.tsx")).toContain("Used only for General AI: Jev never uses it, even at the same service.");
    expect(JEV_RUNS_AT_COPY.address.detail).toBe("A Jev-compatible server you run on this PC or at an HTTPS address.");
    expect(settings).not.toContain("OpenJev");
    expect(review).toContain("must answer the way Jev does: Yes, No or Check this yourself");
    // Each key goes into the slot of the place Jev runs; another address's key is bound to the
    // server (origin) it was saved for.
    expect(settings).toContain('await invoke("decision_provider_key_set", slot === "jev_compatible" ? { key: typedKey, slot, address: jev.address } : { key: typedKey, slot });');
  });
});

describe("always-shown General AI text names no service", () => {
  // JC, 24 Nov: the summary named only Codex, which read as Codex-first and left Claude
  // and the others out. It now names the kinds of option, subscriptions included.
  it("lists the kinds of option, not a service", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
    const assist = readFileSync(new URL("../views/AiAssist.tsx", import.meta.url), "utf8");
    expect(app).toContain("<small>Choose a local AI model on your PC, an online AI service with your API key, or a subscription sign-in where the service allows it.</small>");
    expect(app).not.toContain("or your Codex sign-in");
    expect(assist).toContain("or a subscription sign-in where the service allows it. Each choice");
  });
});