import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { aiModelPlaceholder } from "../views/AiAssist";
import { connectorGuidedTourStepCopy, CONNECTOR_SETTINGS_TOUR_SELECTOR } from "../views/ConnectorGuidedTour";
import type { AiProviderMode } from "../types";

// The Explain with AI settings card (views/AiAssist.tsx AiAssistKeyCard). Its words follow
// the interface wording contract: never promise more safety than the code gives, and always-shown
// help names no AI service.
const card = (readFileSync(new URL("../views/AiAssist.tsx", import.meta.url), "utf8") as string).split("export const AiAssistKeyCard =")[1];
const SENDS_NOW_CAVEAT = "except on buttons marked (sends now)";

describe("Explain with AI settings card", () => {
  it("says the exact-request step is skipped on (sends now) buttons, in the tour's words (#11)", () => {
    const intro = card.slice(card.indexOf('<p className="muted help-copy">'), card.indexOf("</p>", card.indexOf('<p className="muted help-copy">')));
    expect(intro).toContain("You see exactly what will be sent from your projects first, except on buttons marked (sends now).");
    expect(intro).toContain("Test and Refresh models only contact the address you enter.");
    // The old promise ignored What changed, Suggest a change, Walkthrough and follow-up questions.
    expect(card).not.toContain("Nothing from your projects is sent until you&apos;ve seen the exact request");
    expect(intro).toContain(SENDS_NOW_CAVEAT);
  });

  it("gives the Model box a hint that fits the option in use and names no service (P1)", () => {
    expect(aiModelPlaceholder("codex")).toBe("Optional: uses the model set in Codex");
    expect(aiModelPlaceholder("local")).toBe("model name your AI program lists (Refresh models shows them)");
    expect(aiModelPlaceholder("api")).toBe("model name your AI service lists (Refresh models shows them)");
    for (const mode of ["off", "local", "api"] as AiProviderMode[]) {
      // No online model family is suggested for a local AI model on your PC, and no service is named.
      expect(aiModelPlaceholder(mode)).not.toMatch(/gpt|claude|qwen|llama|ChatGPT|OpenAI|Anthropic/i);
    }
    expect(card).toContain("placeholder={aiModelPlaceholder(config.mode, config.format)}");
    expect(card).not.toContain("gpt-5.6, claude-");
  });

  it("points to Refresh models only for the request format it can list (P1 follow-up)", () => {
    // hangar-ai provider_models asks the server only for Chat Completions; for the Messages API
    // (the Anthropic quick-fill, which leaves the Model box empty) Refresh models lists nothing.
    expect(aiModelPlaceholder("api", "chat_completions")).toBe(aiModelPlaceholder("api"));
    expect(aiModelPlaceholder("local", "chat_completions")).toBe(aiModelPlaceholder("local"));
    expect(aiModelPlaceholder("api", "messages_api")).not.toContain("Refresh models");
    expect(aiModelPlaceholder("local", "messages_api")).not.toContain("Refresh models");
    expect(aiModelPlaceholder("api", "messages_api")).toBe("exact model name from your AI service's instructions");
    expect(aiModelPlaceholder("local", "messages_api")).toBe("exact model name from your AI program's settings");
    expect(aiModelPlaceholder("codex", "codex_oauth")).toBe("Optional: uses the model set in Codex");
    for (const mode of ["off", "local", "api"] as AiProviderMode[]) {
      expect(aiModelPlaceholder(mode, "messages_api")).not.toMatch(/gpt|claude|qwen|llama|ChatGPT|OpenAI|Anthropic/i);
    }
    // The backend rule the hint relies on.
    const hangarAi = readFileSync(new URL("../../../../crates/hangar-ai/src/lib.rs", import.meta.url), "utf8") as string;
    const models = hangarAi.slice(hangarAi.indexOf("pub fn provider_models("), hangarAi.indexOf("fn provider_models_probe("));
    expect(models).toContain("if !matches!(config.format, ProviderFormat::ChatCompletions) {");
    expect(models).toContain("return Ok(Vec::new());");
  });
});
