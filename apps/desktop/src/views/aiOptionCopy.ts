import type { AiProviderMode } from "../types";

// AI Connector only. The words for each "Where answers come from" option.

// Owner decision (2026-09-24, the product contract): no AI service may read as built
// into Code Hangar. A service is named only in the label of the option that uses it, and in
// the lines shown while that option is selected, which must say where the text goes. Help text
// that is always on screen stays neutral. This file is the one place those option-derived
// words live; ai-option-copy.test.ts keeps them out of the prose of the other AI screens.

/** The options of "Where answers come from", side by side: no service is privileged. */
export const AI_SOURCE_OPTION: Record<AiProviderMode, string> = {
  off: "Off (nothing is sent)",
  local: "Local AI model on your PC (Ollama, LM Studio, vLLM…)",
  api: "Online AI service with your API key",
  codex: "ChatGPT sign-in through the Codex app"
};

/** Short names of the same options, for the status pill and one-line summaries. */
export const AI_SOURCE_SHORT: Record<AiProviderMode, string> = {
  off: "Off",
  local: "Local AI model",
  api: "Online AI service",
  codex: "Codex app sign-in"
};

/** Shown only while the Codex option is selected: where the approved text goes. */
export const CODEX_OPTION = {
  destination: "OpenAI over the internet, through your installed Codex app",
  sendButton: "Send to OpenAI through Codex",
  sendNote: "Sends the text above to OpenAI over the internet.",
  transport: "Codex sends this text to OpenAI with your ChatGPT sign-in, with its tools off. You see the text that's sent, not every technical message Codex exchanges.",
  fieldHint: "Uses the ChatGPT sign-in you already have in Codex; Code Hangar never copies it. Text you approve goes to OpenAI over the internet, so this isn't offline. Sign in to Codex before you test.",
  guideGoesTo: "Text you approve goes to OpenAI over the internet, so this isn't offline.",
  rewriteNote: (what: string) => `${what} to Codex over the internet, which passes it to OpenAI with your ChatGPT sign-in.`
} as const;
