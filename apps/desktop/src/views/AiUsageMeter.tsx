import { memo, useCallback, useEffect, useState } from "react";
import { Gauge, RotateCcw } from "lucide-react";
import { AI_USAGE_CHANGED_EVENT, connectorApi as api } from "../connectorApi";
import type { AiProviderMode, AiUsageStatus } from "../types";

const CAP_OPTIONS = [10_000, 25_000, 50_000, 100_000, 250_000];

function tokenCount(value: number): string {
  if (value < 1_000) return value.toLocaleString();
  const precision = value < 10_000 ? 1 : 0;
  return `${(value / 1_000).toFixed(precision)}k`;
}

export const AiUsageMeter = memo(function AiUsageMeter({
  projectedInputTokens,
  projectedOutputTokens = 1_200,
  providerMode,
  editable = false,
  projectionLabel = "This request"
}: {
  projectedInputTokens?: number;
  projectedOutputTokens?: number;
  providerMode?: AiProviderMode;
  editable?: boolean;
  /** Names what the projection is for, e.g. "A connection test" in Settings. */
  projectionLabel?: string;
}) {
  const projected = projectedInputTokens == null ? undefined : Math.max(0, Math.round(projectedInputTokens));
  const [status, setStatus] = useState<AiUsageStatus | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(() => {
    void api.aiUsageStatus(projected, projected == null ? undefined : projectedOutputTokens).then(setStatus).catch(() => setStatus(null));
  }, [projected, projectedOutputTokens]);

  useEffect(() => {
    refresh();
    window.addEventListener(AI_USAGE_CHANGED_EVENT, refresh);
    return () => window.removeEventListener(AI_USAGE_CHANGED_EVENT, refresh);
  }, [refresh]);

  if (!status) return null;

  const cap = status.softCapTokens;
  const percentage = cap == null ? 0 : Math.min(100, (status.estimatedTotalTokens / cap) * 100);
  const changeCap = async (value: string) => {
    setBusy(true);
    try {
      setStatus(await api.aiUsageSetSoftCap(value === "none" ? null : Number(value)));
    } finally {
      setBusy(false);
    }
  };
  const reset = async () => {
    setBusy(true);
    try {
      setStatus(await api.aiUsageReset());
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className={`ai-usage-meter ${status.overSoftCap || status.wouldExceedSoftCap ? "warn" : ""}`} aria-label="AI use since Code Hangar opened"
      data-help="Estimated AI use since Code Hangar opened, across all projects and AI features. It's not a bill or a spending limit, and it keeps no prompts or answers.">
      <div className="ai-usage-meter-head">
        <span><Gauge size={14} /> AI use since Code Hangar opened</span>
        <strong>{tokenCount(status.estimatedTotalTokens)}{cap != null ? ` / ${tokenCount(cap)}` : " tokens"}</strong>
      </div>
      {cap != null ? <div className="ai-usage-track" aria-hidden="true"><span style={{ width: `${percentage}%` }} /></div> : null}
      <small>
        {status.requestCount.toLocaleString()} {status.requestCount === 1 ? "request" : "requests"} · about {tokenCount(status.estimatedInputTokens)} tokens sent, about {tokenCount(status.estimatedOutputTokens)} received
      </small>
      {projected != null ? <small>{projectionLabel}: about {tokenCount(projected)} tokens sent, {providerMode === "codex" ? "about" : "up to"} {tokenCount(status.projectedOutputAllowance)} back{providerMode === "codex" ? " (an estimate, not a Codex limit)" : ""}.</small> : null}
      {projected != null && status.wouldExceedSoftCap ? (
        <p><strong>Heads-up:</strong> this would take you past your warning level, to about {tokenCount(status.projectedTotalTokens)} tokens. You can still send it.</p>
      ) : null}
      <small className="muted">
        {providerMode === "local" ? "A local AI model on your PC has no per-token charge. " : ""}These are estimates, not a bill, and prices depend on your AI service. The meter keeps no prompts or answers.
      </small>
      {editable ? (
        <div className="ai-usage-controls">
          <label data-help="Warns you when estimated AI use passes this level. It does not block sends or limit what your AI service charges, and it resets when you close Code Hangar.">
            Warn after
            <select disabled={busy} value={cap == null ? "none" : String(cap)} onChange={(event) => void changeCap(event.target.value)}>
              {CAP_OPTIONS.map((value) => <option value={value} key={value}>{tokenCount(value)} tokens</option>)}
              <option value="none">No usage warning</option>
            </select>
          </label>
          <button type="button" className="secondary-button" disabled={busy || status.requestCount === 0} onClick={() => void reset()}
            data-help="Sets the counts and estimates back to zero, keeping the selected warning cap. It doesn't cancel requests or change anything at your AI service. Available after the first request.">
            <RotateCcw size={14} /> Reset usage estimate
          </button>
        </div>
      ) : null}
    </section>
  );
});
