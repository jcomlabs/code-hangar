import type { AiProviderMode, AiSendDisclosure } from "../types";
import { CODEX_OPTION } from "./aiOptionCopy";

/** Host (and port) of a request address, for people rather than for the transport. */
export function aiRequestHost(url: string): string {
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
}

/** Where an Explain with AI request goes, in words: who receives it and whether it leaves the PC. */
export function aiRequestDestination(mode: AiProviderMode, url: string): string {
  const host = aiRequestHost(url);
  if (mode === "local") return `The local AI model on your PC (${host})`;
  if (mode === "codex") return CODEX_OPTION.destination;
  return `${host} over the internet (your key)`;
}

/** The send button names where the text goes. */
export function aiSendButtonLabel(mode: AiProviderMode): string {
  if (mode === "local") return "Send to the local AI model on your PC";
  if (mode === "codex") return CODEX_OPTION.sendButton;
  return "Send to your AI service";
}

/** The line next to every send button: who gets what, and whether it leaves the PC. */
export function aiSendNote(mode: AiProviderMode): string {
  if (mode === "local") return "Stays on this PC.";
  if (mode === "codex") return CODEX_OPTION.sendNote;
  return "Sends the text above to your AI service over the internet.";
}

/** The model line when the settings name none: whoever answers picks it. */
export function aiRequestModel(mode: AiProviderMode, model: string | null | undefined): string {
  if (model) return model;
  if (mode === "local") return "The model set in your AI program";
  if (mode === "codex") return "The model set in Codex";
  return "Your AI service's default model";
}

/** The raw transport line from the backend, said plainly. The raw text stays under Technical details. */
export function aiTransportSummary(disclosure: Pick<AiSendDisclosure, "mode" | "fallbackRequestBody">): string {
  if (disclosure.mode === "codex") return CODEX_OPTION.transport;
  if (disclosure.fallbackRequestBody) return "The answer arrives bit by bit. If your AI program can't do that, the backup request below is sent once instead.";
  return "The answer arrives in one piece. Nothing is sent again automatically.";
}

export function AiRequestSummary({ disclosure, what }: { disclosure: AiSendDisclosure; what: string }) {
  return (
    <div className="ai-request-summary">
      <strong>What will be sent</strong>
      <dl>
        <div><dt>What</dt><dd>{what}</dd></div>
        <div><dt>Goes to</dt><dd>{aiRequestDestination(disclosure.mode, disclosure.url)}</dd></div>
        <div><dt>Model</dt><dd>{aiRequestModel(disclosure.mode, disclosure.model)}</dd></div>
        <div><dt>Size</dt><dd>{disclosure.sendChars.toLocaleString()} characters (about {disclosure.estTokens.toLocaleString()} tokens)</dd></div>
      </dl>
      <small className="muted">{aiTransportSummary(disclosure)}</small>
    </div>
  );
}
