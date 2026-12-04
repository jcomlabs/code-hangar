import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { MouseEvent as ReactMouseEvent, ReactNode } from "react";
import { AlertTriangle, CheckCircle2, ChevronLeft, ChevronRight, ExternalLink, Info, ListChecks, Loader2, PanelRight, Search, Server, Sparkles, X } from "lucide-react";
import { connectorApi as api } from "../connectorApi";
import { AI_PROVIDER_CHANGED_EVENT, aiExplainKey, announceAiProviderSaved, clearAiTask, hashSnippet, peekJevSetupFocus, requestAiSetup, startAiStreamingTask, useAiTask } from "../aiTasks";
import type { AiLens, AiTaskTarget } from "../aiTasks";
import type { AiExplainPreview, AiLocalProviderCandidate, AiProviderConfig, AiProviderFormat, AiProviderMode, AiSendDisclosure, GeneralAiOptionsView } from "../types";
import { HelpPopover } from "../ui";
import { BackendMessageDetails } from "../BackendMessageDetails";
import { backendErrorText } from "../backendMessage";
import { AiLearningTools } from "./AiLearningTools";
import { AiMarkdown } from "./AiMarkdown";
import { AiRequestSummary, aiSendNote } from "./AiRequestSummary";
import { AiUsageMeter } from "./AiUsageMeter";
import { loadAiModelSuggestions } from "../aiModelSuggestions";
import { AI_SOURCE_OPTION, AI_SOURCE_SHORT, CODEX_OPTION } from "./aiOptionCopy";
import { GENERAL_AI_OPTION_MODES, GeneralAiOptionSwitch, generalAiOptionReady, generalKeyState } from "./GeneralAiOptions";
import { useInlineConfirmFocus } from "../useInlineConfirmFocus";

type Preset = {
  label: string;
  mode: AiProviderMode;
  baseUrl: string;
  format: AiProviderFormat;
  model?: string;
  hint: string;
};

// Quick-fill presets. These are DATA, not defaults: the stored config starts as mode "off", and
// no provider is privileged — local model servers and API providers are offered side by side as
// examples. The user can also type any Chat Completions– or Messages-API–compatible endpoint by hand.
const PRESETS: Preset[] = [
  { label: "Ollama", mode: "local", baseUrl: "http://localhost:11434/v1", format: "chat_completions", hint: "On this PC · no key" },
  { label: "LM Studio", mode: "local", baseUrl: "http://localhost:1234/v1", format: "chat_completions", hint: "On this PC · no key" },
  { label: "vLLM", mode: "local", baseUrl: "http://localhost:8000/v1", format: "chat_completions", hint: "On this PC · no key" },
  { label: "OpenRouter", mode: "api", baseUrl: "https://openrouter.ai/api/v1", format: "chat_completions", hint: "Online · your key · one key for many models" },
  { label: "OpenAI · GPT-5.6", mode: "api", baseUrl: "https://api.openai.com/v1", format: "chat_completions", model: "gpt-5.6", hint: "Online · needs your own OpenAI API key (a ChatGPT subscription won't work)" },
  { label: "Anthropic", mode: "api", baseUrl: "https://api.anthropic.com", format: "messages_api", hint: "Online · needs your own API key (a Claude subscription won't work)" }
];

const EMPTY_CONFIG: AiProviderConfig = { mode: "off", baseUrl: "", model: "", format: "chat_completions" };

/** Best-effort host[:port] for the "where this goes" disclosure. */
function hostLabel(baseUrl: string): string {
  const trimmed = baseUrl.trim();
  if (!trimmed) return "";
  try {
    const url = new URL(trimmed.includes("://") ? trimmed : `http://${trimmed}`);
    return url.host || trimmed;
  } catch {
    return trimmed;
  }
}

/** Plain-language summary of where a send would go: the host, or for the Codex option the
 * service that option uses (named only while that option is selected). */
function providerSummary(config: AiProviderConfig): string {
  if (config.mode === "off") return "nowhere yet: Explain with AI isn't set up";
  if (config.mode === "codex") return CODEX_OPTION.destination;
  const where = hostLabel(config.baseUrl) || "an address you haven't entered yet";
  return config.mode === "local" ? `the local AI model on your PC (${where})` : `${where} over the internet (your key)`;
}

const LENS_NAME: Record<AiLens, string> = { explain: "Explain", review: "Review code" };

export type AiReviewSection = {
  label: "be-careful" | "double-check" | "heads-up" | "what-looks-deliberate" | "unknowns";
  items: string[];
};

const REVIEW_SECTION_ORDER: AiReviewSection["label"][] = [
  "be-careful",
  "double-check",
  "heads-up",
  "what-looks-deliberate",
  "unknowns"
];

/** Parse the deliberately small review schema. Unknown model output stays plain text. */
export function parseAiReviewSections(text: string): AiReviewSection[] {
  const sections = new Map<AiReviewSection["label"], string[]>();
  let current: AiReviewSection["label"] | null = null;
  for (const raw of text.replaceAll("\r\n", "\n").split("\n")) {
    const line = raw.trim();
    const heading = line
      .replace(/^#{1,6}\s*/, "")
      .replace(/^\*\*(.+)\*\*:?$/, "$1")
      .replace(/^\[|\]$/g, "")
      .replace(/:$/, "")
      .toLowerCase()
      .replaceAll(" ", "-");
    if (REVIEW_SECTION_ORDER.includes(heading as AiReviewSection["label"])) {
      current = heading as AiReviewSection["label"];
      if (!sections.has(current)) sections.set(current, []);
      continue;
    }
    if (!current || !line) continue;
    const clean = line.replace(/^[-*•]\s*/, "").trim();
    if (!clean) continue;
    const items = sections.get(current) ?? [];
    if (/^[-*•]\s/.test(line) || items.length === 0) items.push(clean);
    else items[items.length - 1] = `${items[items.length - 1]} ${clean}`;
    sections.set(current, items);
  }
  return REVIEW_SECTION_ORDER
    .map((label) => ({ label, items: sections.get(label) ?? [] }))
    .filter((section) => section.items.length > 0);
}

function AiReviewResult({ text }: { text: string }) {
  const sections = parseAiReviewSections(text);
  if (sections.length === 0) {
    return (
      <div className="ai-review-fallback">
        <small className="muted">The AI didn&apos;t use the usual checklist layout, so here&apos;s its whole answer as written. Nothing was left out.</small>
        <div className="ai-explanation">{text}</div>
      </div>
    );
  }
  const labels: Record<AiReviewSection["label"], string> = {
    "be-careful": "Be careful",
    "double-check": "Double-check",
    "heads-up": "Heads-up",
    "what-looks-deliberate": "What looks deliberate",
    unknowns: "What it couldn't tell"
  };
  return (
    <div className="ai-review-sections">
      {sections.map((section) => (
        <section className={`ai-review-section ${section.label}`} key={section.label}>
          <h4>
            {section.label === "be-careful" ? <AlertTriangle size={15} /> : section.label === "what-looks-deliberate" ? <CheckCircle2 size={15} /> : <Info size={15} />}
            {labels[section.label]}
          </h4>
          <ul>{section.items.map((item, index) => <li key={`${section.label}-${index}`}>{item}</li>)}</ul>
        </section>
      ))}
    </div>
  );
}

/**
 * Where an Explain with AI request points: a file already in the inventory (resolved + gated by
 * node id) or a free-text selection the user made in the preview pane (gated on the exact bytes).
 */
// The target and its task key live in the shared task store: the shell needs both
// to announce an answer that lands while this panel is closed, and it must not
// pull in this lazily-loaded chunk to get them.
export type AiExplainTarget = AiTaskTarget;

const explainKey = aiExplainKey;

/**
 * Explain with AI panel (connector edition only). Non-blocking: it lives docked in the right column
 * (before the comments) or popped out into a draggable floating window, never a modal — so the user
 * can keep working while it thinks. The send runs in the shared aiTasks store, so navigating away
 * does not cancel it and the result stays put when you return. The send-gate runs server-side on
 * the exact bytes (sensitive paths / secrets hard-blocked); this only assembles the request.
 */
export const AiExplainPanel = memo(function AiExplainPanel({
  target,
  docked,
  edge = false,
  collapsed = false,
  onToggleCollapse,
  pos,
  onToggleDock,
  onClose,
  onPosChange
}: {
  target: AiExplainTarget;
  docked: boolean;
  /** Docked to the window's right edge as a small card — used when the current
      view has no Inspector column to host the in-flow docked panel. */
  edge?: boolean;
  /** Edge card collapsed to a thin strip (reclaims its reserved space). */
  collapsed?: boolean;
  onToggleCollapse?: () => void;
  pos: { x: number; y: number };
  onToggleDock: () => void;
  onClose: () => void;
  onPosChange: (pos: { x: number; y: number }) => void;
}) {
  // "fixed" = not draggable (either in-flow docked, or pinned to the right edge).
  const fixed = docked || edge;
  const [lens, setLens] = useState<AiLens>(target.initialLens ?? "explain");
  const key = explainKey(target, lens);
  const task = useAiTask(key);
  const title = target.kind === "file" ? (target.path.split(/[\\/]/).pop() ?? target.path) : target.label;
  const subtitle = target.kind === "file" ? target.path : "Selected text";

  const [preview, setPreview] = useState<AiExplainPreview | null>(null);
  const [config, setConfig] = useState<AiProviderConfig | null>(null);
  const [hasKey, setHasKey] = useState<boolean | null>(null);
  const [models, setModels] = useState<string[]>([]);
  const [modelsMessage, setModelsMessage] = useState<string | null>(null);
  const modelsRequest = useRef(0);
  const cancelModelSuggestions = useCallback(() => { modelsRequest.current++; }, []);
  useEffect(() => {
    cancelModelSuggestions();
    setModels([]);
    setModelsMessage(null);
    return cancelModelSuggestions;
  }, [cancelModelSuggestions, key, target, config]);
  const [level, setLevel] = useState<"vibe" | "engineer">("vibe");
  const [model, setModel] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [disclosure, setDisclosure] = useState<AiSendDisclosure | null>(null);
  const [disclosureBusy, setDisclosureBusy] = useState(false);
  const [disclosureError, setDisclosureError] = useState<string | null>(null);
  const disclosureRequestRef = useRef(0);
  const cancelDisclosure = useCallback(() => {
    disclosureRequestRef.current += 1;
    setDisclosure(null);
    setDisclosureError(null);
    setDisclosureBusy(false);
  }, []);
  // General AI was switched or saved elsewhere: a request shown for the old one can't be sent,
  // and the compose context is read again.
  const [providerRevision, setProviderRevision] = useState(0);
  useEffect(() => {
    const changed = () => { cancelDisclosure(); setProviderRevision((n) => n + 1); };
    window.addEventListener(AI_PROVIDER_CHANGED_EVENT, changed);
    return () => window.removeEventListener(AI_PROVIDER_CHANGED_EVENT, changed);
  }, [cancelDisclosure]);

  useEffect(() => {
    setLens(target.initialLens ?? "explain");
  }, [target]);

  // Load the compose context (provider config, key status, and for a file the gate preview/cost).
  // Re-runs when the target changes. The send itself is detached (store), so this only feeds the
  // pre-send controls; a finished task renders straight from the store without needing any of it.
  // All three loads are local backend reads — the model-list request, an OUTBOUND call to the
  // provider, is deliberately NOT here: the network is only touched on explicit user action.
  useEffect(() => {
    let cancelled = false;
    setPreview(null);
    setError(null);
    const loads: [Promise<AiProviderConfig>, Promise<boolean>, Promise<AiExplainPreview | null>] = [
      api.aiProviderGet(),
      api.aiKeyStatus(),
      target.kind === "file" ? api.aiExplainPreview(target.nodeId) : Promise.resolve(null)
    ];
    void Promise.all(loads)
      .then(([c, k, p]) => {
        if (cancelled) return;
        setConfig(c);
        setHasKey(k);
        setModel(c.model);
        if (p) setPreview(p);
      })
      .catch((err: unknown) => {
        if (cancelled) return;
        setError(err instanceof Error ? err.message : String(err));
      });
    return () => { cancelled = true; };
  }, [key, target, providerRevision]);

  // Invalidate local request preparation before a changed compose context is displayed.
  // This does not cancel an AI task already sent to the session-level task store.
  useLayoutEffect(() => {
    cancelDisclosure();
    return () => { disclosureRequestRef.current += 1; };
  }, [cancelDisclosure, key, lens, level, model, target, config, hasKey]);

  // Explicit, user-initiated model-list fetch from the configured endpoint.
  const refreshModels = () => {
    if (!config || config.mode === "off") return;
    const request = ++modelsRequest.current;
    setModelsMessage("Loading model suggestions…");
    void loadAiModelSuggestions(() => api.aiProviderModels(config.mode, config.baseUrl, config.model, config.format))
      .then((result) => {
        if (request !== modelsRequest.current) return;
        setModels(result.models);
        setModelsMessage(result.message);
      });
  };

  // Drag the floating window by its header (ignored while docked, and when grabbing a header button).
  const dragOffset = useRef<{ dx: number; dy: number } | null>(null);
  const onHeaderMouseDown = (event: ReactMouseEvent<HTMLElement>) => {
    if (fixed) return;
    if ((event.target as HTMLElement).closest("button")) return;
    dragOffset.current = { dx: event.clientX - pos.x, dy: event.clientY - pos.y };
    event.preventDefault();
  };
  useEffect(() => {
    if (fixed) return;
    const onMove = (event: globalThis.MouseEvent) => {
      if (!dragOffset.current) return;
      const x = Math.max(8, Math.min(window.innerWidth - 340, event.clientX - dragOffset.current.dx));
      const y = Math.max(8, Math.min(window.innerHeight - 90, event.clientY - dragOffset.current.dy));
      onPosChange({ x, y });
    };
    const onUp = () => { dragOffset.current = null; };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, [fixed, onPosChange]);

  const providerOff = config?.mode === "off";
  const needsKey = config?.mode === "api" && hasKey === false;
  const noModel = !model.trim() && config?.mode !== "codex";
  const blocked = target.kind === "file" && (preview?.blocked.length ?? 0) > 0;
  const loadingPreview = target.kind === "file" && !preview && !error;
  const estTokens = target.kind === "file" ? (preview?.estTokens ?? 0) : Math.ceil(target.snippet.length / 4);
  const canSend = !providerOff && !needsKey && !noModel && !blocked;

  const send = () => {
    if (!canSend || !disclosure) return;
    const chosenModel = disclosure.model;
    const approvedUrl = disclosure.url;
    startAiStreamingTask(key, lens, title, subtitle, async (onDelta) => {
      const text = await api.aiReadStream(
        target.nodeId,
        target.kind === "text" ? target.snippet : null,
        lens,
        level,
        chosenModel,
        approvedUrl,
        onDelta
      );
      return { result: text, meta: `${chosenModel || config?.model || "model"} · ~${estTokens.toLocaleString()} input tokens` };
    }, undefined, { codex: config?.mode === "codex" });
    cancelDisclosure();
  };

  const showDisclosure = async () => {
    if (!canSend || disclosureBusy) return;
    const request = ++disclosureRequestRef.current;
    setDisclosureBusy(true);
    setDisclosureError(null);
    try {
      const exact = await api.aiSendDisclosure(
        target.nodeId,
        target.kind === "text" ? target.snippet : null,
        lens,
        level,
        model.trim()
      );
      if (request === disclosureRequestRef.current) setDisclosure(exact);
    } catch (err) {
      if (request === disclosureRequestRef.current) {
        setDisclosure(null);
        setDisclosureError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      if (request === disclosureRequestRef.current) setDisclosureBusy(false);
    }
  };

  let body: ReactNode;
  if (task?.status === "pending") {
    body = (
      <div className="ai-streaming-result">
        <div className="ai-thinking">
          <Loader2 className="ai-spin" size={16} />
          <div>
            <strong>{task.result ? "Answering…" : "Thinking…"}</strong>
            <small className="muted">You can keep working. The answer stays here as it arrives.</small>
          </div>
        </div>
        {task.result ? <AiMarkdown text={task.result} className="ai-explanation streaming" /> : null}
        {config?.mode === "codex" ? <button type="button" className="secondary-button" onClick={() => void api.aiCodexCancel().catch((err: unknown) => setError(String(err)))} data-help="Stops the Codex answer. Text already sent can't be taken back.">Stop Codex request</button> : null}
      </div>
    );
  } else if (task?.status === "done") {
    body = (
      <>
        {lens === "review" ? <AiReviewResult text={task.result ?? ""} /> : <AiMarkdown text={task.result ?? ""} className="ai-explanation" />}
        {task.meta ? <small className="muted">{task.meta}</small> : null}
        <small className="muted">This answer is advice. It never moves or deletes files or completes a confirmation for you.</small>
        <button type="button" className="action-button subtle" onClick={() => clearAiTask(key)} data-help="Clears this answer so you can ask again. Nothing is sent until you press Send.">{lens === "review" ? "List risks again…" : "Explain again…"}</button>
      </>
    );
  } else {
    body = (
      <>
        {task?.status === "error" && task.result ? <AiMarkdown text={task.result} className="ai-explanation" /> : null}
        {task?.status === "error" ? (
          <div className="ai-blocked">
            {task.result ? <p><strong>The answer stopped before it finished.</strong></p> : null}
            {/* Plain headline first; the AI service's own words stay visible below it. */}
            <BackendMessageDetails message={task.error ?? ""} context={{ action: "get an answer" }} />
          </div>
        ) : null}
        {error ? <BackendMessageDetails className="ai-blocked" message={error} /> : null}
        {loadingPreview ? <p className="muted">Checking the file before anything is sent…</p> : null}
        {blocked && preview ? (
          <div className="ai-blocked">
            <strong>Nothing was sent. This file can&apos;t go to AI:</strong>
            <ul>{preview.blocked.map((reason, index) => <li key={index}>{reason}</li>)}</ul>
            <small>Private and protected files are never sent to AI.</small>
          </div>
        ) : null}
        {!blocked && config && (target.kind === "text" || preview) ? (
          <>
            {providerOff ? null : (
              <p className="muted">
                Sends {target.kind === "file" ? (preview?.language ? `this ${preview.language} file` : "this file") : "the selected text"}{" "}
                (about {estTokens.toLocaleString()} tokens) to <strong>{providerSummary(config)}</strong> for {lens === "review" ? "a list of risks to check" : "an explanation in plain words"}. You see the exact request first.
              </p>
            )}
            <AiUsageMeter projectedInputTokens={estTokens} providerMode={config.mode} />
            <div className="ai-lens-tabs" role="tablist" aria-label="What to ask the AI">
              <button type="button" role="tab" aria-selected={lens === "explain"} className={lens === "explain" ? "active" : ""} onClick={() => { cancelDisclosure(); setLens("explain"); }} data-help="An explanation of this code in everyday words. Switching tabs sends nothing.">
                <Sparkles size={14} /> Explain
              </button>
              <button type="button" role="tab" aria-selected={lens === "review"} className={lens === "review" ? "active" : ""} onClick={() => { cancelDisclosure(); setLens("review"); }} data-help="A list of risks to check in this code. Nothing is edited or run, and switching tabs sends nothing.">
                <ListChecks size={14} /> Review code
              </button>
            </div>
            <div className="ai-controls">
              <label data-help="Plain language avoids specialist words; Technical detail uses them. Changing it sends nothing.">
                Explanation style
                <select value={level} onChange={(event) => { cancelDisclosure(); setLevel(event.target.value as "vibe" | "engineer"); }}>
                  <option value="vibe">Plain language</option>
                  <option value="engineer">Technical detail</option>
                </select>
              </label>
              <label data-help="The model for this request only. Your default model is set in Settings › AI assistance.">
                Model (this request only)
                <input list="ai-explain-models" value={model} onChange={(event) => { cancelDisclosure(); setModel(event.target.value); }} placeholder="model name" spellCheck={false} autoComplete="off" />
                <datalist id="ai-explain-models">
                  {[...new Set(models)].map((m) => <option key={m} value={m} />)}
                </datalist>
              </label>
              <button type="button" className="action-button subtle" disabled={providerOff} onClick={refreshModels} data-help="Asks your AI service for its list of models. This is the only request sent before you press Send, and only when you click.">
                Refresh models
              </button>
            </div>
            {modelsMessage ? <p className="muted" role="status">{modelsMessage}</p> : null}
            {providerOff ? (
              <div className="ai-blocked ai-setup-needed">
                <p><strong>Explain with AI isn&apos;t set up yet.</strong> Choose where answers come from, then come back here.</p>
                <button type="button" className="secondary-button" onClick={() => requestAiSetup()} data-help="Opens Settings › AI assistance at Set up Explain with AI. Nothing is sent.">Set up Explain with AI</button>
              </div>
            ) : null}
            {needsKey ? (
              <div className="ai-blocked ai-setup-needed">
                <p><strong>No API key saved.</strong> Your online AI service needs your key before anything can be sent.</p>
                <button type="button" className="secondary-button" onClick={() => requestAiSetup()} data-help="Opens Settings › AI assistance, where you can save your API key. Nothing is sent.">Add your API key</button>
              </div>
            ) : null}
            {!providerOff && !needsKey && noModel ? (
              <div className="ai-blocked ai-setup-needed">
                <p><strong>No model chosen.</strong> Type a model name above, or set a default model in Settings › AI assistance.</p>
                <button type="button" className="secondary-button" onClick={() => requestAiSetup()} data-help="Opens Settings › AI assistance, where you can set a default model. Nothing is sent.">Set a default model</button>
              </div>
            ) : null}
            {disclosure ? null : (
              <div className="ai-send-actions">
                <button type="button" className="primary-button" disabled={!canSend || disclosureBusy} onClick={() => void showDisclosure()} data-help="Shows exactly what will be sent and where, before anything goes. Nothing is sent yet.">
                  {disclosureBusy ? <Loader2 className="ai-spin" size={14} /> : <Info size={14} />}
                  See exactly what will be sent
                </button>
              </div>
            )}
            {disclosureError ? <BackendMessageDetails className="ai-blocked" message={disclosureError} context={{ action: "prepare the request" }} /> : null}
            {disclosure ? (
              <section className="ai-send-disclosure" aria-label="Exact AI request">
                <AiRequestSummary
                  disclosure={disclosure}
                  what={target.kind === "file" ? `This file (${title}) and the instructions for the AI` : "The selected text and the instructions for the AI"}
                />
                {/* Open, not collapsed: the person sees exactly what leaves the PC before any send. */}
                <div className="ai-send-disclosure-raw" role="group" aria-label="The exact request">
                  <strong className="ai-send-disclosure-raw-title">The exact request</strong>
                  <div className="ai-send-disclosure-head">
                    <strong>Goes to {disclosure.url}</strong>
                  </div>
                  <pre>{disclosure.requestBody}</pre>
                  {disclosure.fallbackRequestBody ? (
                    <details>
                      <summary data-help="Shows the one-piece version of this same request. If the streamed answer can't be read, Code Hangar sends this exact request once instead.">Backup request (sent only if the answer can&apos;t stream)</summary>
                      <pre>{disclosure.fallbackRequestBody}</pre>
                    </details>
                  ) : null}
                  <details className="ai-send-disclosure-tech">
                    <summary data-help="How the request is sent. Reading this sends nothing.">Technical details</summary>
                    <small className="muted">{disclosure.method} · {disclosure.transport}</small>
                  </details>
                </div>
                <small className="muted">
                  Your key is added at the last moment and is never shown.{" "}
                  {target.kind === "file"
                    ? "When you press Send, Code Hangar reads the file again, so if it changed since, its current text is sent."
                    : "When you press Send, Code Hangar checks the selected text again before it goes."}
                </small>
                <div className="ai-send-actions">
                  <button type="button" className="primary-button" disabled={!canSend} onClick={send} data-help="Sends the request above to your AI now. The answer only explains; it can't change any file.">{lens === "review" ? "Send for a list of risks" : "Send for explanation"}</button>
                  <button type="button" className="secondary-button" onClick={cancelDisclosure} data-help="Closes this request without sending anything.">Cancel</button>
                  <small className="muted ai-send-note">{aiSendNote(disclosure.mode)}</small>
                </div>
              </section>
            ) : null}
          </>
        ) : null}
      </>
    );
  }

  // Clamp the floating position to the viewport at render time too, so shrinking the window can
  // never strand the panel off-screen (the drag handler also clamps live).
  const viewportW = typeof window !== "undefined" ? window.innerWidth : 1280;
  const viewportH = typeof window !== "undefined" ? window.innerHeight : 800;
  const floatingStyle = !fixed
    ? { left: Math.max(8, Math.min(viewportW - 60, pos.x)), top: Math.max(8, Math.min(viewportH - 60, pos.y)) }
    : undefined;

  // Collapsed edge card: a thin strip on the right that reclaims its reserved
  // space; click to expand. Mirrors the right-pane collapse affordance.
  if (edge && collapsed) {
    return (
      <button
        className="ai-explain-panel-collapsed"
        type="button"
        onClick={onToggleCollapse}
        title={`Expand ${lens === "review" ? LENS_NAME.review : "Explain with AI"}: ${title}`}
        aria-label={`Expand ${lens === "review" ? LENS_NAME.review : "Explain with AI"}: ${title}`}
        data-help="Opens the Explain with AI panel again. Nothing is sent."
      >
        <ChevronLeft size={15} />
        {lens === "review" ? <ListChecks size={14} /> : <Sparkles size={14} />}
      </button>
    );
  }

  return (
    <div
      className={`ai-explain-panel ${edge ? "edge" : docked ? "docked" : "floating"}`}
      style={floatingStyle}
      role="dialog"
      aria-label={`${lens === "review" ? "Review code:" : "Explain with AI:"} ${title}`}
    >
      <header className="ai-explain-panel-header" onMouseDown={onHeaderMouseDown}>
        <div className="ai-explain-panel-title">
          <strong>{lens === "review" ? <ListChecks size={14} /> : <Sparkles size={14} />} {lens === "review" ? LENS_NAME.review : "Explain with AI"}</strong>
          <span title={subtitle}>{title}</span>
        </div>
        <div className="ai-explain-panel-actions">
          {edge && onToggleCollapse ? (
            <button className="icon-button" type="button" onClick={onToggleCollapse} title="Collapse to the edge" aria-label="Collapse Explain with AI to the edge" data-help="Shrinks this panel to a thin strip on the edge. The answer is kept.">
              <ChevronRight size={15} />
            </button>
          ) : null}
          <button className="icon-button" type="button" onClick={onToggleDock} title={fixed ? "Pop out into a floating window" : "Dock to the side"} aria-label={fixed ? "Pop out into a floating window" : "Dock to the side"} data-help={fixed ? "Moves this panel into a window you can drag. The answer is kept." : "Docks this panel to the side of the window. The answer is kept."}>
            {fixed ? <ExternalLink size={15} /> : <PanelRight size={15} />}
          </button>
          <button className="icon-button" type="button" onClick={() => { cancelDisclosure(); onClose(); }} aria-label="Close Explain with AI" data-help="Closes this panel. An answer that is still arriving keeps going, and Code Hangar tells you when it is ready."><X size={15} /></button>
        </div>
      </header>
      <div className="ai-explain-panel-body">
        {body}
        {config ? (
          <AiLearningTools
            key={target.kind === "file" ? `learning:file:${target.nodeId}` : `learning:text:${target.nodeId}:${hashSnippet(target.snippet)}`}
            target={target}
            config={config}
            model={model.trim()}
            level={level}
            destination={providerSummary(config)}
            canSend={canSend}
            explanation={task?.result ?? ""}
          />
        ) : null}
      </div>
    </div>
  );
});

/**
 * Settings card to configure the AI provider (connector edition only). The user chooses Off
 * (default — nothing leaves the machine), a local model server (loopback only, keyless), or an
 * external API provider (their own endpoint + key). No provider is hardcoded; the key, when
 * used, lives only in the Windows Credential Manager — never in the app DB or logs.
 */
type ProviderDraft = Pick<AiProviderConfig, "baseUrl" | "model" | "format">;
export type ProviderDrafts = Partial<Record<AiProviderMode, ProviderDraft>>;

/**
 * Switching "Where answers come from": remember what was typed for the current choice and
 * show what was typed for the next one (or empty fields). A value typed for one choice never
 * carries over to another, so an online address can never end up in the "on this PC" fields.
 */
export function switchProviderDraft(drafts: ProviderDrafts, current: AiProviderConfig, nextMode: AiProviderMode): { drafts: ProviderDrafts; next: AiProviderConfig } {
  const kept: ProviderDrafts = { ...drafts, [current.mode]: { baseUrl: current.baseUrl, model: current.model, format: current.format } };
  const restored = kept[nextMode] ?? { baseUrl: "", model: "", format: nextMode === "codex" ? "codex_oauth" : "chat_completions" };
  return { drafts: kept, next: { mode: nextMode, ...restored } };
}

type ProviderCall = (mode: AiProviderMode, baseUrl: string, model: string, format: AiProviderFormat) => Promise<unknown>;

/** Test and save: the same test as "Test without saving", then the same save as "Save", only after the test answered. */
export async function testThenSaveProvider(config: AiProviderConfig, test: ProviderCall, save: ProviderCall): Promise<void> {
  const baseUrl = config.baseUrl.trim();
  const model = config.model.trim();
  await test(config.mode, baseUrl, model, config.format);
  await save(config.mode, baseUrl, model, config.format);
}

/**
 * The empty Model box's hint for the option and request format in use. An AI server on this
 * PC runs only the models it has, and always-shown help names no service, so neither hint
 * suggests one.
 */
export function aiModelPlaceholder(mode: AiProviderMode, format: AiProviderFormat = "chat_completions"): string {
  if (mode === "codex") return "Optional: uses the model set in Codex";
  // Refresh models lists names only for Chat Completions (hangar-ai provider_models returns
  // an empty list for any other format without asking), so only that hint points to it.
  if (format !== "chat_completions") {
    return mode === "local" ? "exact model name from your AI program's settings" : "exact model name from your AI service's instructions";
  }
  if (mode === "local") return "model name your AI program lists (Refresh models shows them)";
  return "model name your AI service lists (Refresh models shows them)";
}

/** Open the settings disclosure that holds this card, unless another AI section is already open. */
function openEnclosingSection(element: HTMLElement | null) {
  const section = element?.closest("details");
  if (!section || section.open) return;
  if (section.parentElement?.querySelector(":scope > details[open]")) return;
  section.open = true;
}

/**
 * Fill the per-choice details from what is saved for each General AI option, so choosing another option under
 * Where answers come from shows its saved details instead of empty fields. The active option is
 * the one on screen, so it isn't kept here.
 */
export function draftsFromSavedOptions(view: GeneralAiOptionsView): ProviderDrafts {
  const drafts: ProviderDrafts = {};
  for (const mode of GENERAL_AI_OPTION_MODES) {
    if (mode === view.active || !generalAiOptionReady(view, mode)) continue;
    const option = mode === "api" ? view.online : mode === "local" ? view.local : view.codex;
    drafts[mode] = { baseUrl: option.baseUrl, model: option.model, format: option.format || (mode === "codex" ? "codex_oauth" : "chat_completions") };
  }
  return drafts;
}

/** A key being typed belongs to this online service even before the key is saved. */
export function providerKeyOrigin(config: Pick<AiProviderConfig, "mode" | "baseUrl">): string | null {
  if (config.mode !== "api") return null;
  try {
    const url = new URL(config.baseUrl);
    return ["http:", "https:"].includes(url.protocol) ? url.origin : null;
  } catch { return null; }
}

type PendingApiKey = { origin: string | null; value: string };
export function retainProviderKey(draft: PendingApiKey | null, next: Pick<AiProviderConfig, "mode" | "baseUrl">) {
  return draft?.origin && draft.origin === providerKeyOrigin(next) ? draft : null;
}

export const AiAssistKeyCard = memo(function AiAssistKeyCard({ onOpenFiles }: { onOpenFiles?: () => void }) {
  const [config, setConfig] = useState<AiProviderConfig | null>(null);
  // The three options side by side and for which service the online key is saved (never the key).
  const [options, setOptions] = useState<GeneralAiOptionsView | null>(null);
  // "Use the saved key for {host}": the second step, naming the service the key will go to.
  const [confirmKeyFor, setConfirmKeyFor] = useState<string | null>(null);
  // A key saved by an older build without a service needs confirmation before replacement.
  const [confirmReplace, setConfirmReplace] = useState<string | null>(null);
  const [pendingKey, setPendingKey] = useState<PendingApiKey | null>(null);
  const [models, setModels] = useState<string[]>([]);
  const [modelsMessage, setModelsMessage] = useState<string | null>(null);
  const modelsRequest = useRef(0);
  const cancelModelSuggestions = useCallback(() => { modelsRequest.current++; }, []);
  useEffect(() => {
    cancelModelSuggestions();
    setModelsMessage(null);
    return cancelModelSuggestions;
  }, [cancelModelSuggestions, config]);
  const [localCandidates, setLocalCandidates] = useState<AiLocalProviderCandidate[]>([]);
  const [discovering, setDiscovering] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  // A failed test or save: the backend's words, presented with a plain headline and the
  // original text visible (Codex's own reason, for example), plus what didn't change.
  const [failure, setFailure] = useState<{ raw: string; action: string; unchanged?: string } | null>(null);
  const showFailure = (err: unknown, action: string, unchanged?: string) => {
    setMessage(null);
    setFailure({ raw: backendErrorText(err), action, unchanged });
  };
  // "tested" after Test and save succeeded, "saved" after a plain Save: both show the next step.
  const [ready, setReady] = useState<"tested" | "saved" | null>(null);
  // What was typed for each choice, so switching "Where answers come from" never silently
  // throws it away, and a value typed for one choice never carries over to another.
  const drafts = useRef<Partial<Record<AiProviderMode, ProviderDraft>>>({});
  const cardRef = useRef<HTMLDivElement>(null);
  // Keyboard focus (UI-7): each key confirmation opens on its Cancel; Cancel or
  // Escape goes back to the button that opened it; once done (or when that button
  // is gone or off), focus goes to the API key box. Above the early return.
  const keyInputRef = useRef<HTMLInputElement>(null);
  const replaceConfirm = useInlineConfirmFocus(confirmReplace ? "replace" : null, () => [keyInputRef.current]);
  const savedKeyConfirm = useInlineConfirmFocus(confirmKeyFor ? `use:${confirmKeyFor}` : null, () => [keyInputRef.current]);
  const cancelReplace = () => {
    replaceConfirm.markCancelled();
    setConfirmReplace(null);
  };
  const cancelUseKey = () => {
    savedKeyConfirm.markCancelled();
    setConfirmKeyFor(null);
  };

  // Local backend reads only — no mount-time model fetch: the outbound call to the
  // endpoint happens only on the explicit Test / Save / Refresh models actions.
  useEffect(() => {
    // Read now, before the Jev card clears it: when "Set up Jev" brought the person here,
    // opening this section would push the Jev card they asked for off the screen.
    const jevIsDestination = peekJevSetupFocus();
    void Promise.all([api.aiProviderGet(), api.aiGeneralOptionsGet().catch(() => null)])
      .then(([c, saved]) => {
        setConfig(c);
        setOptions(saved);
        if (saved) drafts.current = draftsFromSavedOptions(saved);
        // Nothing set up yet: open this section so the first step is on screen.
        if (c.mode === "off" && !jevIsDestination) openEnclosingSection(cardRef.current);
      })
      .catch((err: unknown) => {
        setConfig(EMPTY_CONFIG);
        setMessage(err instanceof Error ? err.message : String(err));
      });
  }, []);

  if (!config) {
    return (
      <div className="dashboard-card" ref={cardRef}>
        <h3>General AI</h3>
        <p className="muted">Loading your settings…</p>
      </div>
    );
  }

  const keyOrigin = providerKeyOrigin(config);
  const keyValue = pendingKey && pendingKey.origin === keyOrigin ? pendingKey.value : "";
  const selectConfig = (next: AiProviderConfig) => {
    setPendingKey((draft) => retainProviderKey(draft, next));
    setConfirmKeyFor(null);
    setConfirmReplace(null);
    setConfig(next);
  };

  const update = (patch: Partial<AiProviderConfig>) => {
    setReady(null);
    selectConfig({ ...config, ...patch });
  };

  // Local backend read only: the options and the key's service after a save, switch or key change.
  const reloadOptions = async () => {
    try {
      setOptions(await api.aiGeneralOptionsGet());
    } catch {
      // Keep what is shown; the next save or switch reads again.
    }
  };

  // One click: the saved details of that option become the ones in use. Nothing is typed again,
  // and nothing is sent.
  const switchToOption = async (mode: AiProviderMode) => {
    setBusy(true);
    setMessage(null);
    setFailure(null);
    setReady(null);
    setConfirmKeyFor(null);
    try {
      const said = await api.aiGeneralOptionUse(mode);
      const active = await api.aiProviderGet();
      // What was typed for the other options stays; the one now in use shows its saved details.
      const kept: ProviderDrafts = { ...drafts.current, [config.mode]: { baseUrl: config.baseUrl, model: config.model, format: config.format } };
      delete kept[active.mode];
      drafts.current = kept;
      selectConfig(active);
      setLocalCandidates([]);
      announceAiProviderSaved();
      setMessage(said);
      await reloadOptions();
    } catch (err) {
      showFailure(err, "switch to that option", "What was in use didn't change.");
    } finally {
      setBusy(false);
    }
  };

  const changeMode = (nextMode: AiProviderMode) => {
    const switched = switchProviderDraft(drafts.current, config, nextMode);
    drafts.current = switched.drafts;
    setMessage(null);
    setFailure(null);
    setLocalCandidates([]);
    update(switched.next);
  };

  const applyPreset = (preset: Preset) => {
    setMessage(null);
    setFailure(null);
    update({
      mode: preset.mode,
      baseUrl: preset.baseUrl,
      format: preset.format,
      model: preset.model ?? ""
    });
  };

  const discoverLocal = async () => {
    setDiscovering(true);
    setMessage(null);
    setFailure(null);
    try {
      const found = await api.aiLocalDiscover();
      setLocalCandidates(found);
      setMessage(found.length === 0
        ? "No AI program answered on this PC. Start Ollama, LM Studio or a similar program, then try again."
        : `Found ${found.length} AI ${found.length === 1 ? "server" : "servers"} on this PC. Choose one below, then press Test and save.`);
    } catch (err) {
      setLocalCandidates([]);
      setMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setDiscovering(false);
    }
  };

  const selectLocalCandidate = (candidate: AiLocalProviderCandidate) => {
    update({ mode: "local", baseUrl: candidate.baseUrl, format: candidate.format, model: candidate.models[0] ?? "" });
    setModels(candidate.models);
    setMessage(`${candidate.label} filled in. Press Test and save to start using it.`);
  };

  // Best-effort model dropdown for the given (draft) config — read-only, never persists.
  const refreshModels = (cfg: AiProviderConfig) => {
    const request = ++modelsRequest.current;
    if (cfg.mode === "off" || cfg.mode === "codex") {
      setModels([]);
      setModelsMessage(null);
      return;
    }
    setModelsMessage("Loading the model list…");
    void loadAiModelSuggestions(() => api.aiProviderModels(cfg.mode, cfg.baseUrl.trim(), cfg.model.trim(), cfg.format))
      .then((result) => {
        if (request !== modelsRequest.current) return;
        setModels(result.models);
        setModelsMessage(result.message);
      });
  };

  const save = async () => {
    setBusy(true);
    setMessage(null);
    setFailure(null);
    setReady(null);
    try {
      // aiProviderSet validates the config server-side (and loopback for a local endpoint).
      await api.aiProviderSet(config.mode, config.baseUrl.trim(), config.model.trim(), config.format);
      // The Jev and Second opinion card on this page shows where General AI sends; tell it.
      announceAiProviderSaved();
      void reloadOptions();
      if (config.mode === "off") {
        setMessage("Explain with AI is off. Nothing will be sent.");
      } else {
        setMessage("Settings saved. They haven't been tested yet.");
        setReady("saved");
      }
      refreshModels(config);
    } catch (err) {
      showFailure(err, "save these settings", "Nothing was saved.");
    } finally {
      setBusy(false);
    }
  };

  const test = async () => {
    setBusy(true);
    setMessage(null);
    setFailure(null);
    setReady(null);
    try {
      // Non-destructive: probe the on-screen draft WITHOUT persisting it, so a connectivity check
      // never overwrites the saved provider.
      await api.aiProviderTest(config.mode, config.baseUrl.trim(), config.model.trim(), config.format);
      setMessage("It answered the test. These settings aren't saved yet: press Test and save, or Save.");
      refreshModels(config);
    } catch (err) {
      showFailure(err, "test these settings", "Your saved settings didn't change.");
    } finally {
      setBusy(false);
    }
  };

  // The one-click path: the same test as Test without saving, then the same save as Save,
  // and only when the test answered. Either step failing leaves the saved settings unchanged.
  const testAndSave = async () => {
    setBusy(true);
    setMessage(null);
    setFailure(null);
    setReady(null);
    try {
      await testThenSaveProvider(
        config,
        (mode, baseUrl, model, format) => api.aiProviderTest(mode, baseUrl, model, format),
        (mode, baseUrl, model, format) => api.aiProviderSet(mode, baseUrl, model, format)
      );
      announceAiProviderSaved();
      void reloadOptions();
      setMessage("It answered the test, and your settings are saved.");
      setReady("tested");
      refreshModels(config);
    } catch (err) {
      showFailure(err, "test these settings", "Nothing was saved.");
    } finally {
      setBusy(false);
    }
  };

  const saveKey = async (replaceConfirmed: boolean) => {
    if (!keyOrigin || !keyValue.trim()) return;
    const replaces = generalKeyState(options, config.baseUrl).replaces;
    setConfirmReplace(null);
    // Only a legacy key without a service needs this extra step.
    if (replaces && !replaceConfirmed) {
      setConfirmReplace(replaces);
      return;
    }
    setBusy(true);
    setMessage(null);
    setFailure(null);
    setConfirmKeyFor(null);
    try {
      // Tied to the service at the address on screen, and sent only there, whichever option is
      // in use: "Saved for api.openai.com, used when you choose Online AI service."
      const said = await api.aiKeySet(keyValue.trim(), config.baseUrl.trim(), replaceConfirmed);
      setPendingKey(null);
      setMessage(`API key saved in Windows Credential Manager. ${said}`);
      await reloadOptions();
    } catch (err) {
      setMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const clearKey = async () => {
    setBusy(true);
    setMessage(null);
    setFailure(null);
    setConfirmKeyFor(null);
    setConfirmReplace(null);
    try {
      await api.aiKeyClear();
      setMessage("Cleared the General AI keys from this PC.");
    } catch (err) {
      setMessage(err instanceof Error ? err.message : String(err));
    } finally {
      await reloadOptions();
      setBusy(false);
    }
  };

  // Second step of "Use the saved key for {host}": the backend refuses when the saved online
  // address changed since, so the key only ever goes to the service named here.
  const confirmSavedKeyFor = async (host: string) => {
    setBusy(true);
    setMessage(null);
    setFailure(null);
    try {
      setMessage(await api.aiKeyUseForOnline(host));
      await reloadOptions();
    } catch (err) {
      setMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setConfirmKeyFor(null);
      setBusy(false);
    }
  };

  const showEndpoint = config.mode !== "off";
  const showKey = config.mode === "api";
  const keyState = generalKeyState(options, config.baseUrl);
  const savedKeyTarget = keyState.canUseSavedKeyFor;
  const hasSavedKey = options?.key.saved ?? false;
  const anyOptionSaved = options !== null && GENERAL_AI_OPTION_MODES.some((mode) => generalAiOptionReady(options, mode));

  return (
    <div
      ref={cardRef}
      className="dashboard-card ai-provider-card"
      data-help="Set up Explain with AI. Each field and button has its own help. Setting this up never lets AI edit or clean up your files."
    >
      <div className="ai-card-head">
        <div className="heading-with-help">
          <h3>General AI</h3>
          <HelpPopover title="Which option should I pick?" compact>
            <p>A local AI model on your PC runs in a program you start yourself, such as Ollama or LM Studio. Your project text stays on this PC.</p>
            <p>An online AI service gets only the text you approve, at the address shown before sending, with your own API key. A chat app subscription isn&apos;t an API key. A sign-in through the Codex app uses the account you already signed in with there instead, and Code Hangar never reads your sign-in. With either, text you approve goes over the internet.</p>
          </HelpPopover>
        </div>
        <span className={`ai-status-pill ${config.mode === "off" ? "off" : "on"}`}>{AI_SOURCE_SHORT[config.mode] ?? AI_SOURCE_SHORT.off}</span>
      </div>
      <p className="muted help-copy">
        Explain with AI uses only this. Choose where answers come from, add the details, then test and save. After that, right-click a file and choose <strong>Explain file with AI</strong>. You see exactly what will be sent from your projects first, except on buttons marked (sends now). Test and Refresh models only contact the address you enter.
      </p>

      {options && anyOptionSaved ? <GeneralAiOptionSwitch view={options} busy={busy} onUse={(mode) => void switchToOption(mode)} /> : null}

      <div className="ai-section">
        <p className="ai-section-head">Step 1</p>
        <div className="ai-field">
          <label htmlFor="ai-mode">Where answers come from</label>
          <select
            id="ai-mode"
            data-help="Choose Off, a local AI model on your PC, an online AI service with your API key, or a subscription sign-in where the service allows it. Each choice keeps what you typed for it; Save makes the choice active."
            value={config.mode}
            onChange={(event) => changeMode(event.target.value as AiProviderMode)}
          >
            <option value="off">{AI_SOURCE_OPTION.off}</option>
            <option value="local">{AI_SOURCE_OPTION.local}</option>
            <option value="api">{AI_SOURCE_OPTION.api}</option>
            <option value="codex">{AI_SOURCE_OPTION.codex}</option>
          </select>
        </div>
      </div>

      {showEndpoint ? (
        <>
          <div className="ai-section">
            <p className="ai-section-head">Step 2 · Details</p>
            {config.mode === "local" ? (
              <div className="ai-local-discovery">
                <div>
                  <strong>Local AI programs already running on this PC</strong>
                  <small className="muted">Looks for programs like Ollama or LM Studio on this PC, only when you click.</small>
                </div>
                <button type="button" className="secondary-button" disabled={busy || discovering} onClick={() => void discoverLocal()} data-help="Looks for AI programs running on this PC now. No project text is sent, and choosing one still needs Test and save.">
                  {discovering ? <Loader2 className="ai-spin" size={14} /> : <Search size={14} />}
                  Find local AI programs on this PC
                </button>
                {localCandidates.length > 0 ? (
                  <div className="ai-local-results" aria-label="Local AI programs found on this PC">
                    {localCandidates.map((candidate) => (
                      <div className="ai-local-result" key={candidate.baseUrl}>
                        <Server size={16} />
                        <div>
                          <strong>{candidate.label}</strong>
                          <small>{candidate.baseUrl} · {candidate.models.length} {candidate.models.length === 1 ? "model" : "models"}</small>
                        </div>
                        <button type="button" className="action-button subtle" onClick={() => selectLocalCandidate(candidate)} data-help="Fills in this local AI program and its first model. Nothing is saved or sent until you test or save.">Use</button>
                      </div>
                    ))}
                  </div>
                ) : null}
              </div>
            ) : null}
            {config.mode !== "codex" ? <div className="ai-preset-row">
              <span className="muted">Fill in the details for:</span>
              {PRESETS.filter((p) => p.mode === config.mode).map((preset) => (
                <button key={preset.label} type="button" className="ai-preset-chip" title={preset.hint} onClick={() => applyPreset(preset)} data-help={`${preset.hint}. Fills in the details only; nothing is connected, downloaded or saved.`}>
                  {preset.label}
                </button>
              ))}
            </div> : null}

          <div className="ai-field">
            <label htmlFor="ai-base-url">{config.mode === "codex" ? "Installed Codex program (codex.exe)" : "Address of your local AI program (URL)"}</label>
            <input
              id="ai-base-url"
              data-help={config.mode === "codex" ? "The full path to your installed Codex program. Use only a copy you trust: Code Hangar runs it for the explanations you approve." : "The address of your AI program or service. For a local AI model on your PC it must start with http://localhost or http://127.0.0.1."}
              value={config.baseUrl}
              onChange={(event) => update({ baseUrl: event.target.value })}
              placeholder={config.mode === "codex" ? "C:\\…\\codex.exe" : config.mode === "local" ? "http://localhost:11434/v1" : "https://…/v1"}
              spellCheck={false}
              autoComplete="off"
            />
            <small className="muted">
              {config.mode === "codex" ? CODEX_OPTION.fieldHint : config.mode === "local"
                ? "Must be an address on this PC (it starts with http://localhost or http://127.0.0.1). Most local AI programs end with /v1: copy it from your AI program's settings."
                : "Copy the address from your AI service's instructions. Most end with /v1; for the Messages API format, leave /v1 off."}
            </small>
          </div>

          <div className="ai-field">
            <label htmlFor="ai-format">{config.mode === "codex" ? "Sign-in" : "Request format your AI program uses"}</label>
            <select
              id="ai-format"
              disabled={config.mode === "codex"}
              data-help="Match what your AI program or service expects: Chat Completions or Messages API. This isn't a model or a quality setting."
              value={config.format}
              onChange={(event) => update({ format: event.target.value as AiProviderFormat })}
            >
              <option value="chat_completions">Chat Completions (most local AI programs and online services)</option>
              <option value="messages_api">Messages API</option>
              {config.mode === "codex" ? <option value="codex_oauth">Codex sign-in (managed by Codex)</option> : null}
            </select>
          </div>
          </div>

          <div className="ai-section">
            <p className="ai-section-head">Model</p>
          <div className="ai-field">
            <label htmlFor="ai-model">Model</label>
            <input
              id="ai-model"
              data-help="The exact model name your AI program or service offers, or a suggestion from Refresh models. Typing a name doesn't download anything."
              list="ai-provider-models"
              value={config.model}
              onChange={(event) => update({ model: event.target.value })}
              placeholder={aiModelPlaceholder(config.mode, config.format)}
              spellCheck={false}
              autoComplete="off"
            />
            <datalist id="ai-provider-models">
              {[...new Set(models)].map((m) => <option key={m} value={m} />)}
            </datalist>
            <button type="button" className="secondary-button" disabled={busy || config.mode === "codex"} onClick={() => refreshModels(config)} data-help="Asks the address above for its list of models, to fill the suggestions. Nothing else is sent, and only when you click.">
              Refresh models
            </button>
            {modelsMessage ? <p className="muted" role="status">{modelsMessage}</p> : null}
          </div>
          </div>

          {showKey ? (
            <div className="ai-section">
              <p className="ai-section-head">API key<span className={`ai-status-pill ${keyState.pill === "Saved" ? "on" : "warn"}`}>{keyState.pill}</span></p>
              <div className="ai-field">
                <div className="ai-key-row">
                  <input ref={keyInputRef} type="password" aria-label="API key" placeholder="your API key" value={keyValue} onChange={(event) => setPendingKey({ origin: keyOrigin, value: event.target.value })} autoComplete="off" spellCheck={false} data-help="Your AI service's API key, not the password of a chat app subscription. Save key stores it in Windows Credential Manager on this PC." />
                  <button type="button" ref={replaceConfirm.triggerRef("replace")} className="secondary-button" disabled={busy || keyValue.trim().length < 12 || !keyOrigin} onClick={() => void saveKey(false)} data-help="Saves a key for the address above in Windows Credential Manager. Each online service keeps its own General AI key.">Save key</button>
                  <button type="button" className="secondary-button" disabled={busy || !hasSavedKey} onClick={() => void clearKey()} data-help="Windows asks before clearing every General AI key saved on this PC. The keys stay valid at their services.">Remove all General AI keys</button>
                </div>
                {keyState.note ? <small className="muted" role="status">{keyState.note}</small> : null}
                {(options?.key.savedHosts?.length ?? 0) > 1 && keyState.pill === "Saved" ? <small className="muted">Saved General AI keys on this PC: {options?.key.savedHosts?.join(", ")}.</small> : null}
                {confirmReplace ? (
                  <div className="ai-key-confirm" role="group" aria-label="Replace the saved key" onKeyDown={replaceConfirm.onConfirmKeyDown(cancelReplace, busy)}>
                    <p role="alert"><strong>This replaces the key saved for {confirmReplace}, and that key is no longer kept on this PC. Save the new key for the address above?</strong></p>
                    <button type="button" className="secondary-button" disabled={busy} onClick={() => void saveKey(true)} data-help="Saves the new key for the address above and replaces the older key whose service is unknown.">Yes, replace it</button>
                    <button type="button" className="secondary-button" autoFocus disabled={busy} onClick={cancelReplace} data-help="Goes back without saving. The saved key stays as it is.">Cancel</button>
                  </div>
                ) : null}
                {savedKeyTarget ? (
                  confirmKeyFor === savedKeyTarget ? (
                    <div className="ai-key-confirm" role="group" aria-label="Use the saved key" onKeyDown={savedKeyConfirm.onConfirmKeyDown(cancelUseKey, busy)}>
                      <p role="alert"><strong>Send the saved key to {savedKeyTarget} from now on? Only say yes if it&apos;s that service&apos;s key.</strong></p>
                      <button type="button" className="secondary-button" disabled={busy} onClick={() => void confirmSavedKeyFor(savedKeyTarget)} data-help="Second confirmation: the saved key is used for this service from now on, and no longer for the one it was saved for. Nothing is sent now.">Yes, use it for {savedKeyTarget}</button>
                      <button type="button" className="secondary-button" autoFocus disabled={busy} onClick={cancelUseKey} data-help="Goes back without changing anything. The saved key stays tied to the service it was saved for.">Cancel</button>
                    </div>
                  ) : (
                    <button type="button" ref={savedKeyConfirm.triggerRef(`use:${savedKeyTarget}`)} className="action-button subtle" disabled={busy} onClick={() => setConfirmKeyFor(savedKeyTarget)} data-help="First step: asks you to confirm once more before the saved key is sent to this service. Nothing is sent now.">Use the saved key for {savedKeyTarget}…</button>
                  )
                ) : null}
                <small className="muted">Stored only in Windows Credential Manager, never in Code Hangar&apos;s data file or logs. Sent only to the service it was saved for. Used only for General AI: Jev never uses it, even at the same service.</small>
              </div>
            </div>
          ) : null}

          <p className="muted ai-where">Requests go to <strong>{providerSummary(config)}</strong>.</p>
        </>
      ) : (
        <p className="muted ai-where">Explain with AI is off. Nothing leaves this PC until you choose where answers come from.</p>
      )}

      <AiUsageMeter
        projectedInputTokens={showEndpoint ? 17 : undefined}
        projectedOutputTokens={16}
        providerMode={config.mode}
        projectionLabel="A connection test"
        editable
      />
      <div className="ai-section ai-actions-section">
        <p className="ai-section-head">{showEndpoint ? "Step 3 · Test and save" : "Save"}</p>
        <div className="ai-provider-actions">
          {showEndpoint ? (
            <button type="button" className="primary-button" disabled={busy} onClick={() => void testAndSave()} data-help="Sends a tiny test message to the settings above and saves them only if it answers. No project file is sent; an online service may charge for a few tokens.">Test and save</button>
          ) : null}
          <button type="button" className={showEndpoint ? "secondary-button" : "primary-button"} disabled={busy} onClick={() => void save()} data-help="Saves these settings without testing them. If an AI is chosen, Code Hangar will also request its model list; no project text is sent. The API key is saved separately.">Save</button>
          {showEndpoint ? (
            <button type="button" className="secondary-button" disabled={busy} onClick={() => void test()} data-help="Sends a tiny test message to the settings on screen, without saving it. No project file is sent; an API test may consume paid tokens.">Test without saving</button>
          ) : null}
          {config.mode === "codex" ? <button type="button" className="secondary-button" onClick={() => void api.aiCodexCancel().then((cancelled) => setMessage(cancelled ? "Stopping Codex. Text it already sent can't be taken back." : "Codex isn't running a request.")).catch((err: unknown) => setMessage(String(err)))} data-help="Stops the Codex explanation or test that's running. Text already sent can't be taken back, and you stay signed in to Codex.">Stop Codex request</button> : null}
        </div>
        {message ? <small className="muted ai-message" role="status">{message}</small> : null}
        {failure ? (
          <div className="ai-message ai-test-failure" role="status">
            <BackendMessageDetails message={failure.raw} context={{ action: failure.action }} />
            {failure.unchanged ? <small className="muted">{failure.unchanged}</small> : null}
          </div>
        ) : null}
        {ready && config.mode !== "off" ? (
          <div className="ai-ready-card" role="status">
            <p>
              <strong>{ready === "tested" ? "Ready." : "Saved."}</strong> Try it: open a project&apos;s Files, right-click a file and choose <strong>Explain file with AI</strong>.
              {ready === "saved" ? " If it doesn't answer, come back and press Test and save." : ""}
            </p>
            {onOpenFiles ? <button type="button" className="secondary-button" onClick={onOpenFiles} data-help="Opens Files in the current project so you can right-click a file. Nothing is sent.">Open Files</button> : null}
          </div>
        ) : null}
      </div>
    </div>
  );
});
