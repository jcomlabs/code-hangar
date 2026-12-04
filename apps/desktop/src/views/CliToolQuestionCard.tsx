import { useEffect, useState } from "react";
import { api } from "../api";
import { backendErrorLine } from "../backendMessage";

/**
 * Settings › System: when opening a project's command-line tool asks Windows.
 * The first opening of each tool in each project always asks; this switch only
 * decides whether an updated tool (a changed program) asks again.
 */
export function CliToolQuestionCard() {
  const [askWhenUpdated, setAskWhenUpdated] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    api.cliAskWhenToolUpdates()
      .then((value) => { if (current) setAskWhenUpdated(value); })
      .catch((reason: unknown) => { if (current) setError(backendErrorLine(reason, "read this setting")); });
    return () => { current = false; };
  }, []);

  // This edition can't open command-line tools: nothing to set.
  if (askWhenUpdated === null && !error) return null;

  const change = async (enabled: boolean) => {
    setBusy(true);
    setError(null);
    try {
      setAskWhenUpdated(await api.setCliAskWhenToolUpdates(enabled));
    } catch (reason) {
      setError(backendErrorLine(reason, "change this setting", { unchanged: "The setting wasn't changed." }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="dashboard-card" data-help="When opening a project's command-line tool (such as Claude Code or Codex) asks Windows to confirm.">
      <h3>Command-line tools</h3>
      <p className="muted help-copy">The first time you open a tool in a project, Windows asks you to confirm. After that it opens straight away.</p>
      {askWhenUpdated !== null ? (
        <label className="toggle-row" data-help="On: when a tool's program changes, for example after an update, Windows asks again before it opens. Off: only the first opening asks, and a different program always asks.">
          <input
            type="checkbox"
            checked={askWhenUpdated}
            disabled={busy}
            onChange={(event) => void change(event.target.checked)}
          />
          <span>Ask again each time the CLI updates<small>Recommended. An updated tool is a new program, so you confirm it once more.</small></span>
        </label>
      ) : null}
      {error ? <p className="scan-error">{error}</p> : null}
    </div>
  );
}
