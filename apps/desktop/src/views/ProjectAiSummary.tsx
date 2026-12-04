import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { requestAiSetup, startAiTask, useAiTask } from "../aiTasks";
import { connectorApi } from "../connectorApi";
import type { AiExplainPreview, AiProviderMode, AiSendDisclosure } from "../types";
import { AiMarkdown } from "./AiMarkdown";
import { AiUsageMeter } from "./AiUsageMeter";
import { AiRequestSummary, aiSendButtonLabel, aiSendNote } from "./AiRequestSummary";

export const ProjectAiSummary = memo(function ProjectAiSummary({ projectId }: { projectId: number }) {
  const [configured, setConfigured] = useState(false);
  const [providerKnown, setProviderKnown] = useState(false);
  const [providerMode, setProviderMode] = useState<AiProviderMode>("off");
  const [providerModel, setProviderModel] = useState("");
  const [preview, setPreview] = useState<AiExplainPreview | null>(null);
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
  const [level, setLevel] = useState("vibe");
  const taskKey = `summary:${projectId}`;
  const task = useAiTask(taskKey);
  const loading = task?.status === "pending";

  // A new project/level must never accept an older exact-request preview.
  // Already-dispatched summaries remain owned by the session-level task store.
  useLayoutEffect(() => {
    cancelDisclosure();
    return () => { disclosureRequestRef.current += 1; };
  }, [cancelDisclosure, projectId, level, providerModel, providerMode]);

  useEffect(() => {
    let cancelled = false;
    setConfigured(false);
    setPreview(null);
    setDisclosure(null);
    setDisclosureError(null);
    void connectorApi.aiProviderGet()
      .then((config) => {
        if (cancelled) return;
        setConfigured(config.mode !== "off");
        setProviderKnown(true);
        setProviderMode(config.mode);
        setProviderModel(config.model);
        if (config.mode !== "off") {
          void connectorApi.aiSummarizeProjectPreview(projectId, level)
            .then((next) => { if (!cancelled) setPreview(next); })
            .catch(() => { if (!cancelled) setPreview(null); });
        }
      })
      .catch(() => {
        if (!cancelled) setConfigured(false);
      });
    return () => {
      cancelled = true;
    };
  }, [level, projectId]);

  if (!configured) {
    // Make the feature findable before it is set up. Stays silent while loading or when
    // the AI settings can't be read, so nothing claims a state it hasn't checked.
    return providerKnown ? (
      <div className="project-summary-ai project-summary-ai-off">
        <span><strong>Summarize with AI</strong> Off until Explain with AI is set up.</span>
        <button type="button" className="secondary-button compact" onClick={() => requestAiSetup()} data-help="Opens Settings › AI assistance, where you choose where answers come from. Nothing is sent.">Set up Explain with AI</button>
      </div>
    ) : null;
  }

  const blocked = (preview?.blocked.length ?? 0) > 0;

  const reviewRequest = async () => {
    if (!preview || blocked || disclosureBusy) return;
    const request = ++disclosureRequestRef.current;
    setDisclosureBusy(true);
    setDisclosureError(null);
    try {
      const exact = await connectorApi.aiSummarizeProjectDisclosure(projectId, level, providerModel);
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

  const summarize = () => {
    if (!disclosure) return;
    const approvedModel = disclosure.model;
    startAiTask(taskKey, "summary", "Project summary", undefined, async () => {
      const summary = await connectorApi.aiSummarizeProject(projectId, level, approvedModel);
      return {
        result: summary.summary,
        meta: `${summary.model} · about ${summary.estimatedInputTokens} tokens sent`
      };
    }, undefined, { codex: providerMode === "codex" });
    cancelDisclosure();
  };

  return (
    <div className="project-summary-ai" data-help="Optional: ask your AI for a plain summary of this project from its README and project files such as package.json. Private files and secrets are blocked, and nothing is sent until you press Send.">
      <div className="project-summary-ai-controls">
        <label className="project-summary-ai-style" data-help="Plain language avoids specialist words; Technical uses them. Changing it sends nothing.">
          Style
          <select value={level} onChange={(event) => { cancelDisclosure(); setLevel(event.target.value); }} disabled={loading}>
            <option value="vibe">Plain language</option>
            <option value="engineer">Technical</option>
          </select>
        </label>
        {disclosure ? null : (
          <button type="button" className="action-button subtle" disabled={loading || disclosureBusy || !preview || blocked} onClick={() => void reviewRequest()} data-help="Shows exactly what would be sent and where, before anything goes. Nothing is sent yet.">
            {loading ? "Summarizing…" : disclosureBusy ? "Preparing the request…" : task?.status === "done" ? "Summarize again…" : "Summarize with AI…"}
          </button>
        )}
      </div>
      {preview ? <AiUsageMeter projectedInputTokens={preview.estTokens} providerMode={providerMode} /> : <small className="muted">Working out the size of the request…</small>}
      {loading && providerMode === "codex" ? <button type="button" className="secondary-button" onClick={() => void connectorApi.aiCodexCancel().catch((err: unknown) => setDisclosureError(String(err)))} data-help="Stops the Codex answer. Text already sent can't be taken back.">Stop Codex request</button> : null}
      {blocked ? <small className="warning-inline">Nothing was sent. {preview?.blocked.join(" ")}</small> : null}
      {disclosureError ? <small className="warning-inline">{disclosureError}</small> : null}
      {disclosure ? (
        <section className="ai-send-disclosure" aria-label="Exact project summary request">
          <AiRequestSummary disclosure={disclosure} what="This project's README and project files" />
          {/* Open, not collapsed: the person sees exactly what leaves the PC before any send. */}
          <div className="ai-send-disclosure-raw" role="group" aria-label="The exact request">
            <strong className="ai-send-disclosure-raw-title">The exact request</strong>
            <div className="ai-send-disclosure-head">
              <strong>Goes to {disclosure.url}</strong>
            </div>
            <pre>{disclosure.requestBody}</pre>
            <details className="ai-send-disclosure-tech">
              <summary data-help="How the request is sent. Reading this sends nothing.">Technical details</summary>
              <small className="muted">{disclosure.method} · {disclosure.transport}</small>
            </details>
          </div>
          <small className="muted">This is the request as it is now. When you press Send, Code Hangar reads the project files again, so if they changed, their current text is sent. Your key is added at the last moment and is never shown.</small>
          <div className="ai-send-actions">
            <button type="button" className="primary-button" disabled={loading} onClick={summarize} data-help="Sends the request above to your AI now. The summary only explains; it can't change any file.">
              {loading ? "Summarizing…" : aiSendButtonLabel(disclosure.mode)}
            </button>
            <button type="button" className="secondary-button" disabled={loading} onClick={cancelDisclosure} data-help="Closes this request without sending anything.">Cancel</button>
            <small className="muted ai-send-note">{aiSendNote(disclosure.mode)}</small>
          </div>
        </section>
      ) : null}
      {task?.status === "error" ? <small className="warning-inline">{task.error}</small> : null}
      {task?.status === "done" ? (
        <div className="project-summary-ai-result">
          <AiMarkdown text={task.result ?? ""} className="project-summary-ai-copy" />
          {task.meta ? <small className="muted">{task.meta}</small> : null}
        </div>
      ) : null}
    </div>
  );
});
