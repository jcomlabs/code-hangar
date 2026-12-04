import { AlertTriangle } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { AI_REQUESTS_CHANGED_EVENT } from "../aiTasks";
import type { AgentActionRequest, AiPurgeItem } from "../types";

/**
 * Settings › Connected AI apps: the permanent deletes AI apps asked for (owner decision of
 * 15 Oct 2026). Nothing is asked one by one: the requests wait here, and the person deletes
 * the whole list at once, with Code Hangar's own double confirmation (the review and its
 * Windows question). A very dangerous setting, off by default, lets AI apps skip the list.
 */
const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";
const connectorApiLoader = connectorFrontendBuild
  ? () => import("../connectorApi").then((module) => module.connectorApi)
  : null;

async function requireConnectorApi() {
  if (!connectorApiLoader) {
    throw new Error("This version of Code Hangar doesn't include this feature.");
  }
  return connectorApiLoader();
}

/**
 * A request that waits in one of the person's own lists (a permanent delete, or a key to type):
 * shown there, not in the request list.
 */
export function isAiPurgeRequest(request: Pick<AgentActionRequest, "kind" | "detail">): boolean {
  return request.kind === "ai_action"
    && /(mutation_(final_remove_start|delete_backup_start)|request_key_entry)\b/u.test(request.detail ?? "");
}

export const AI_PURGE_DANGER_FIRST = "Let AI apps delete permanently?\n\nDANGEROUS. Code Hangar recommends leaving this off.\n\nWith this on, when a connected AI app asks to delete permanently an item in a recovery folder, or a backup, from its projects, Windows asks you at once, naming what goes, as when you delete in Code Hangar. A Yes deletes it for good: a mistaken or misled AI app could destroy the only copy of your files, and nothing can bring them back. It stays on until you turn it off.\n\nContinue?";
export const AI_PURGE_DANGER_SECOND = "Last check.\n\nBefore you turn this on, make a backup somewhere AI apps can't reach. You can turn it off here at any time; Windows asks once more now. Turn it on anyway?";

function itemsText(items: AiPurgeItem[]): string {
  const shown = items.slice(0, 8).map((item) => `- ${item.label} (asked by ${item.appName})`);
  if (items.length > 8) shown.push(`- and ${items.length - 8} more`);
  return shown.join("\n");
}

export function AiPurgeCard({
  confirm,
  onReviewRecovery,
  initialItems = null,
  initialWithoutAsking = null
}: {
  confirm: (message: string) => Promise<boolean>;
  /** Opens Recovery's permanent-delete review with only these recovery-folder items. */
  onReviewRecovery?: (entryIds: number[]) => void;
  initialItems?: AiPurgeItem[] | null;
  initialWithoutAsking?: boolean | null;
}) {
  const [items, setItems] = useState<AiPurgeItem[] | null>(initialItems);
  const [withoutAsking, setWithoutAsking] = useState<boolean | null>(initialWithoutAsking);
  const [working, setWorking] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      const connectorApi = await requireConnectorApi();
      // Requests whose items are already gone are closed first.
      await connectorApi.aiPurgeSettle().catch(() => 0);
      const [queue, skip] = await Promise.all([connectorApi.aiPurgeQueue(), connectorApi.aiPurgeWithoutAsking()]);
      setItems(queue.filter((item) => !item.gone));
      setWithoutAsking(skip);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    if (initialItems === null) void reload();
  }, [initialItems, reload]);

  useEffect(() => {
    const again = () => void reload();
    window.addEventListener(AI_REQUESTS_CHANGED_EVENT, again);
    return () => window.removeEventListener(AI_REQUESTS_CHANGED_EVENT, again);
  }, [reload]);

  const run = async (work: () => Promise<void>) => {
    setWorking(true);
    try {
      await work();
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setWorking(false);
      await reload();
    }
  };

  const backups = (items ?? []).filter((item) => item.kind === "backup");
  const recovery = (items ?? []).filter((item) => item.kind === "recovery");

  const deleteBackups = async () => {
    if (backups.length === 0) return;
    if (!(await confirm(`Delete ${backups.length === 1 ? "this backup" : `these ${backups.length} backups`} permanently? AI apps asked for this.\n\n${itemsText(backups)}\n\nReview each backup in Windows before confirming. This can't be undone.`))) return;
    await run(async () => {
      const outcome = await (await requireConnectorApi()).aiPurgeDeleteBackups(backups.map((item) => item.requestId));
      setMessage(outcome.problems.length === 0
        ? `Deleted ${outcome.deleted} ${outcome.deleted === 1 ? "backup" : "backups"} permanently.`
        : `Deleted ${outcome.deleted}. Not deleted: ${outcome.problems.join(" ")}`);
    });
  };

  const reviewRecovery = () => {
    if (recovery.length === 0 || !onReviewRecovery) return;
    setMessage("Recovery's permanent-delete review shows exactly what goes, with anything that must go together. Nothing is deleted until you confirm there and in Windows.");
    onReviewRecovery(recovery.map((item) => item.targetId));
  };

  const reject = async (item: AiPurgeItem) => {
    if (!(await confirm(`Take this out of the list? ${item.appName}'s request is closed and nothing is deleted.\n\n${item.label}`))) return;
    await run(async () => {
      await (await requireConnectorApi()).agentRequestResolve(item.requestId, false, {});
      setMessage("Taken out of the list. Nothing was deleted.");
    });
  };

  const toggleWithoutAsking = async () => {
    const next = !withoutAsking;
    const waiting = (items ?? []).length;
    const backlog = waiting > 0
      ? `\n\nThe ${waiting} ${waiting === 1 ? "item" : "items"} already in this list will then be asked about, one by one.`
      : "";
    if (next && (!(await confirm(AI_PURGE_DANGER_FIRST + backlog)) || !(await confirm(AI_PURGE_DANGER_SECOND)))) return;
    await run(async () => {
      setWithoutAsking(await (await requireConnectorApi()).setAiPurgeWithoutAsking(next));
    });
  };

  return (
    <div className="dashboard-card danger-card ai-purge-card" data-help="Permanent deletes AI apps asked for. They wait here until you delete the whole list at once. Nothing is deleted before that.">
      <h3><AlertTriangle size={13} /> Permanent deletes AI apps asked for{items && items.length > 0 ? ` (${items.length})` : ""}</h3>
      <small>
        An AI app may ask to delete permanently an item in a recovery folder, or a backup, that came from its projects.
        Nothing is deleted when it asks: the requests wait here, and you delete the list at once. Code Hangar asks you
        in Windows before anything goes, and checks every protection again. (With &quot;Let AI apps delete permanently&quot;
        on, Windows asks you about each one at once instead.)
      </small>
      {items === null ? null : items.length === 0 ? (
        <small className="muted">Nothing waiting.</small>
      ) : (
        items.map((item) => (
          <div className="automation-agent-row" key={`ai-purge-${item.requestId}`}>
            <div>
              <strong>{item.kind === "backup" ? "Backup" : "Recovery folder item"}</strong>
              <small>{item.label} · asked by {item.appName}</small>
            </div>
            <button type="button" className="secondary-button slim" disabled={working} onClick={() => void reject(item)} data-help="Takes this request out of the list. Nothing is deleted.">
              Take out
            </button>
          </div>
        ))
      )}
      {recovery.length > 0 ? (
        <button type="button" className="danger-button" disabled={working || !onReviewRecovery} onClick={reviewRecovery} data-help="Opens the permanent-delete review with only these items. You confirm there, then Windows asks once more.">
          Review and delete {recovery.length} {recovery.length === 1 ? "item" : "items"} permanently…
        </button>
      ) : null}
      {backups.length > 0 ? (
        <button type="button" className="danger-button" disabled={working} onClick={() => void deleteBackups()} data-help="Shows each backup in Windows before you confirm deletion of the list.">
          Delete {backups.length} {backups.length === 1 ? "backup" : "backups"} permanently…
        </button>
      ) : null}
      <label className="toggle-row ai-purge-without-asking" data-help="Dangerous, off by default. With it on, an AI app's permanent delete is asked in Windows at once, as when you delete in Code Hangar, instead of waiting in this list.">
        <input type="checkbox" checked={withoutAsking === true} disabled={working || withoutAsking === null} onChange={() => void toggleWithoutAsking()} />
        <span>
          <strong><AlertTriangle size={13} /> Let AI apps delete permanently (dangerous)</strong>
          <small>
            Off by default, and Code Hangar recommends leaving it off. With it on, an AI app&apos;s permanent delete doesn&apos;t
            wait in this list: Windows asks you at once, naming what goes, as when you delete in Code Hangar. A Yes can&apos;t be
            undone. It stays on until you turn it off.
          </small>
        </span>
      </label>
      {message ? <small className="muted" role="status">{message}</small> : null}
      {error ? <p className="scan-error" role="alert">{error}</p> : null}
    </div>
  );
}
