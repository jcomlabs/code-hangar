import { useCallback, useEffect, useState } from "react";

import type { AgentActionRequest, AutomationActivityEntry } from "../types";

const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";
const connectorApiLoader = connectorFrontendBuild
  ? () => import("../connectorApi").then((module) => module.connectorApi)
  : null;

/** The switch's words, the same in Settings and the History panel. */
export const AI_HIDDEN_NOTICES_LABEL = "Tell me when an AI app starts something while Code Hangar is hidden";
export const AI_HIDDEN_NOTICES_HELP =
  "On by default. While Code Hangar is near the clock or minimized, a Windows notice says when a connected AI app starts a backup, puts files or old copies back, saves into a file, or sends to Code Hangar's AI or the second opinion. It names the app and the file or project, never what is inside. Click it to open Code Hangar. AI apps can't turn this off.";
/** Said on the page when the switch changes elsewhere (Settings or a History panel). */
export const AI_HIDDEN_NOTICES_CHANGED_EVENT = "codehangar-ai-hidden-notices-changed";

/** The person's notices switch: read once, changed by them alone. `on` is null while loading. */
export function useAiHiddenNotices(): { on: boolean | null; busy: boolean; error: string | null; change: (next: boolean) => Promise<void> } {
  const [on, setOn] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    if (!connectorApiLoader) return;
    const load = () => void connectorApiLoader()
      .then((connector) => connector.aiHiddenNoticesEnabled())
      .then((value) => { if (current) setOn(value); })
      .catch(() => { if (current) setOn(null); });
    load();
    window.addEventListener(AI_HIDDEN_NOTICES_CHANGED_EVENT, load);
    return () => {
      current = false;
      window.removeEventListener(AI_HIDDEN_NOTICES_CHANGED_EVENT, load);
    };
  }, []);
  const change = useCallback(async (next: boolean) => {
    if (!connectorApiLoader) return;
    setBusy(true);
    try {
      const connector = await connectorApiLoader();
      await connector.setAiHiddenNoticesEnabled(next);
      setOn(next);
      setError(null);
      window.dispatchEvent(new Event(AI_HIDDEN_NOTICES_CHANGED_EVENT));
    } catch (reason: unknown) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  }, []);
  return { on, busy, error, change };
}

/** Settings › AI assistance: the person's switch for notices while Code Hangar is hidden. */
export function AiHiddenNoticesSwitch() {
  const { on, busy, error, change } = useAiHiddenNotices();
  return (
    <div className="dashboard-card" data-help={AI_HIDDEN_NOTICES_HELP}>
      <label className="toggle-row">
        <input type="checkbox" checked={on === true} disabled={busy || on === null} onChange={() => void change(on !== true)} />
        <span>
          <strong>{AI_HIDDEN_NOTICES_LABEL}</strong>
          <small>{AI_HIDDEN_NOTICES_HELP}</small>
        </span>
      </label>
      {error ? <p className="scan-error" role="alert">Couldn&apos;t change this: {error}</p> : null}
    </div>
  );
}

/** The History panel's one-click way to stop the notices (and to turn them back on). */
function AiHiddenNoticesShortcut() {
  const { on, busy, error, change } = useAiHiddenNotices();
  if (on === null) return null;
  return (
    <p className="muted ai-hidden-notices-shortcut">
      {on ? "Windows tells you when an AI app starts something while Code Hangar is hidden. " : "Windows notices about AI apps are off. "}
      <button type="button" className="secondary-button slim" disabled={busy} onClick={() => void change(!on)} data-help={AI_HIDDEN_NOTICES_HELP}>
        {on ? "Turn these notices off" : "Turn them back on"}
      </button>
      {error ? <span role="alert"> Couldn&apos;t change this: {error}</span> : null}
    </p>
  );
}

/**
 * Settings › AI assistance: one AI app's own history, newest first. Each row is what the app
 * asked for or had Code Hangar do, whether it was done, and when. The activity log never holds
 * file contents, answers or keys, so neither does this.
 */

/** The activity log's name for an action an AI app had Code Hangar carry out. */
export const AI_APP_ACTION_METHOD = "ai_app_action";

/** A row's words: an action Code Hangar carried out says what it was in plain words. */
export function aiAppHistoryRow(entry: AutomationActivityEntry, labelFor: (method: string) => string): { what: string; outcome: string; reason: string | null } {
  const done = entry.status === "allowed";
  if (entry.method === AI_APP_ACTION_METHOD) {
    const cut = entry.detail.indexOf(". Not done: ");
    return {
      what: cut >= 0 ? entry.detail.slice(0, cut) : entry.detail,
      outcome: done ? "Done" : "Not done",
      reason: cut >= 0 ? entry.detail.slice(cut + ". Not done: ".length) : null
    };
  }
  return { what: labelFor(entry.method), outcome: done ? "Allowed" : entry.status === "denied" ? "Refused" : entry.status, reason: done ? null : entry.detail };
}

function localTime(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString();
}

export function AiAppHistory({ agentId, appName, labelFor, pendingRequests }: {
  agentId: number; appName: string; labelFor: (method: string) => string;
  pendingRequests?: readonly Pick<AgentActionRequest, "id" | "agentId">[];
}) {
  const [entries, setEntries] = useState<AutomationActivityEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Queue polling creates fresh arrays. Only a change in this app's requests
  // can add a decision to its history.
  const pendingIds = pendingRequests?.filter((request) => request.agentId === agentId).map((request) => request.id).join(",");
  useEffect(() => {
    let current = true;
    if (!connectorApiLoader) return;
    void connectorApiLoader()
      .then((connector) => connector.automationActivityForApp(agentId, 100))
      .then((list) => {
        if (current) {
          setEntries(list);
          setError(null);
        }
      })
      .catch((reason: unknown) => { if (current) setError(reason instanceof Error ? reason.message : String(reason)); });
    return () => { current = false; };
  }, [agentId, pendingIds]);
  let body;
  if (error) body = <p className="scan-error" role="alert">Couldn&apos;t load {appName}&apos;s history: {error}</p>;
  else if (entries === null) body = <p className="muted" role="status">Loading {appName}&apos;s history…</p>;
  else if (entries.length === 0) body = <p className="muted">{appName} hasn&apos;t asked Code Hangar for anything yet.</p>;
  else body = (
    <div className="automation-activity-list" aria-label={`${appName}'s history, newest first`}>
      {entries.map((entry) => {
        const row = aiAppHistoryRow(entry, labelFor);
        return (
          <div key={entry.id}>
            <strong>{row.what}</strong>
            <span className={entry.status === "allowed" ? "status-good" : "status-warning"}>{row.outcome}</span>
            <small>{appName} · {localTime(entry.createdAt)}</small>
            {row.reason ? <p>{row.reason}</p> : null}
          </div>
        );
      })}
    </div>
  );
  return (
    <>
      <AiHiddenNoticesShortcut />
      {body}
    </>
  );
}
