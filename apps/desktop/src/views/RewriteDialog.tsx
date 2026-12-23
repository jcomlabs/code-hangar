import { memo, useEffect, useState } from "react";
import { AlertTriangle, RotateCcw, Wand2, X } from "lucide-react";

import { connectorApi } from "../connectorApi";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import type { AiProviderConfig, AiRewriteProposal, AiSuggestionApplyResult } from "../types";
import { AiUsageMeter } from "./AiUsageMeter";
import { CODEX_OPTION } from "./aiOptionCopy";

export interface RewriteTarget {
  nodeId: number;
  projectId: number;
  label: string;
  snippet: string;
}

function providerHost(baseUrl: string): string | null {
  try {
    return new URL(baseUrl).host || null;
  } catch {
    return null;
  }
}

/** Where "Prepare suggestion" sends the selection. This button has no separate
 * request preview, so the destination is named right next to it. */
export function rewriteDestinationNote(config: AiProviderConfig | null): string {
  const what = "Sends your selected text and your instruction";
  if (!config) return `${what} to the AI you set up in Settings › AI assistance.`;
  const host = providerHost(config.baseUrl);
  switch (config.mode) {
    case "local":
      return `${what} to the local AI model on your PC${host ? ` (${host})` : ""}. Stays on this PC.`;
    case "api":
      return `${what} to ${host ?? "your online AI service"} over the internet.`;
    case "codex":
      return CODEX_OPTION.rewriteNote(what);
    default:
      return "Explain with AI isn't set up yet, so nothing can be sent. Set it up in Settings › AI assistance.";
  }
}

export const RewriteDialog = memo(function RewriteDialog({
  target,
  fileName,
  onClose,
  onRun,
  onApply,
  onUndo
}: {
  target: RewriteTarget;
  fileName: string;
  onClose: () => void;
  onRun: (instruction: string, level: string) => Promise<AiRewriteProposal>;
  onApply: (proposalId: string) => Promise<AiSuggestionApplyResult>;
  /** Resolves false when the person cancels the undo confirmation: nothing changed. */
  onUndo: (nodeId: number, sessionId: string) => Promise<boolean | void>;
}) {
  const [instruction, setInstruction] = useState("");
  const [level, setLevel] = useState("vibe");
  const [proposal, setProposal] = useState<AiRewriteProposal | null>(null);
  const [applied, setApplied] = useState<AiSuggestionApplyResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmed, setConfirmed] = useState(false);
  const [undoing, setUndoing] = useState(false);
  const [provider, setProvider] = useState<AiProviderConfig | null>(null);

  useEffect(() => {
    let current = true;
    void connectorApi.aiProviderGet().then((config) => { if (current) setProvider(config); }).catch(() => undefined);
    return () => { current = false; };
  }, []);

  const run = async () => {
    if (!instruction.trim()) return;
    setBusy(true);
    setError(null);
    setProposal(null);
    setApplied(null);
    setConfirmed(false);
    try {
      setProposal(await onRun(instruction.trim(), level));
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setBusy(false);
    }
  };

  const apply = async () => {
    if (!proposal || !confirmed) return;
    setBusy(true);
    setError(null);
    try {
      setApplied(await onApply(proposal.proposalId));
      setConfirmed(false);
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setBusy(false);
    }
  };

  const undo = async () => {
    if (!applied) return;
    setUndoing(true);
    setError(null);
    try {
      const undone = await onUndo(applied.nodeId, applied.sessionId);
      // A cancelled confirmation changed nothing: stay here, with the change still saved.
      if (undone === false) {
        setUndoing(false);
        return;
      }
      onClose();
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
      setUndoing(false);
    }
  };

  // Escape is the Close button: anything already saved stays saved.
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onClose);
  const unchanged = proposal !== null && proposal.original === proposal.replacement;
  const projectedInputTokens = Math.ceil((target.snippet.length + instruction.trim().length) / 4) + 350;
  const projectedOutputTokens = Math.min(4_096, Math.max(256, Math.ceil(target.snippet.length / 4) + 128));

  return (
    <div className="modal-overlay" ref={dialogRef} onKeyDown={onDialogKeyDown} role="dialog" aria-modal="true" aria-label="Suggest a change to the selected text">
      <div className="modal rewrite-dialog">
        <header className="rewrite-head">
          <strong><Wand2 size={16} /> Suggest a change to this selection</strong>
          <button className="icon-button" type="button" onClick={onClose} aria-label="Close" data-help="Close this window. Anything already saved stays saved, and nothing else changes.">
            <X size={16} />
          </button>
        </header>

        <p className="rewrite-scope">Only the text you selected in <strong>{fileName}</strong> can change. If that text appears more than once, the file changed, or the result would break the file, nothing is written.</p>

        <label className="rewrite-instruction" data-help="Say in your own words what the AI should change in the selected text. This is sent with the text when you press Prepare suggestion.">
          In plain language, what should change?
          <input
            data-dialog-initial-focus
            value={instruction}
            onChange={(event) => setInstruction(event.target.value)}
            placeholder="For example: make this message friendlier, without changing what the button does"
            spellCheck
            autoComplete="off"
            maxLength={1000}
            disabled={busy || applied !== null}
          />
        </label>
        <div className="rewrite-controls">
          <select value={level} onChange={(event) => setLevel(event.target.value)} aria-label="Suggestion style" data-help="Choose how the AI changes the text: the smallest, easy-to-follow change, or a precise change for a technical reader." disabled={busy || applied !== null}>
            <option value="vibe">Small, easy to follow</option>
            <option value="engineer">Precise, for technical readers</option>
          </select>
          <button type="button" className="primary-button" data-help="Sends the selected text and your instruction to your AI right away, without a separate preview. Nothing is written to the file." disabled={busy || !instruction.trim() || applied !== null} onClick={() => void run()}>
            {busy && !proposal ? "Preparing suggestion…" : proposal === null ? "Prepare suggestion (sends now)" : "Prepare again (sends now)"}
          </button>
        </div>
        <p className="muted rewrite-destination">{rewriteDestinationNote(provider)}</p>
        <AiUsageMeter projectedInputTokens={projectedInputTokens} projectedOutputTokens={projectedOutputTokens} />

        {error ? <div className="warning"><AlertTriangle size={15} /> {error}</div> : null}

        {proposal && !applied ? (
          <>
            <section className="rewrite-summary" aria-label="What would change, in plain words">
              <h4>What would change</h4>
              <p>{proposal.summary}</p>
            </section>
            <div className="rewrite-diff">
              <div className="rewrite-col">
                <h4>Selected now</h4>
                <pre>{proposal.original}</pre>
              </div>
              <div className="rewrite-col">
                <h4>Proposed</h4>
                <pre>{proposal.replacement}</pre>
              </div>
            </div>
            {unchanged ? <div className="muted">The suggestion is the same as your text, so there's nothing to save.</div> : null}
            <div className="warning rewrite-danger">
              <AlertTriangle size={15} />
              Only your selected text changes. A previous version is saved first, so you can undo.
            </div>
            <div className="rewrite-actions">
              <label className="rewrite-confirm">
                <input type="checkbox" checked={confirmed} onChange={(event) => setConfirmed(event.target.checked)} />
                I've read the text before and after and want to save the change
              </label>
              <button type="button" className="primary-button" data-help="Write the proposed text into the file in place of your selection. A previous version is saved first." disabled={!confirmed || busy || unchanged} onClick={() => void apply()}>
                {busy ? "Saving…" : "Save this suggestion"}
              </button>
            </div>
          </>
        ) : null}

        {applied ? (
          <section className="rewrite-applied" role="status">
            <strong>Suggestion saved</strong>
            <p>{applied.message}</p>
            <div className="rewrite-actions">
              <button type="button" data-help="Put the file back to how it was before this AI change. Code Hangar asks first." onClick={() => void undo()} disabled={undoing}>
                <RotateCcw size={15} /> {undoing ? "Undoing…" : "Undo this AI change"}
              </button>
              <button type="button" className="primary-button" data-help="Close this window and keep the change." onClick={onClose}>Done</button>
            </div>
          </section>
        ) : null}
      </div>
    </div>
  );
});
