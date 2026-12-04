import { KeyRound } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { AI_REQUESTS_CHANGED_EVENT } from "../aiTasks";
import type { AiKeyEntryItem } from "../types";

/**
 * Settings › Connected AI apps: the AI keys AI apps asked the person to type (owner decision of
 * 15 Oct 2026). An app never handles a key: it asks, and the person types the key here, into
 * Code Hangar's own key store. The app learns only that a key is now saved.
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

/** What the key is for, in the words Settings › AI assistance uses. */
export function aiKeyEntryLabel(item: Pick<AiKeyEntryItem, "entry" | "host">): string {
  if (item.entry === "jev") return "Jev at TypeSafe";
  if (item.entry === "jev_openrouter") return "Jev at OpenRouter";
  return item.host ? `General AI at ${item.host}` : "General AI (no online service address saved yet)";
}

export function AiKeyEntryCard({ initialItems = null }: { initialItems?: AiKeyEntryItem[] | null }) {
  const [items, setItems] = useState<AiKeyEntryItem[] | null>(initialItems);
  const [working, setWorking] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    try {
      setItems(await (await requireConnectorApi()).aiKeyEntryQueue());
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

  if (items === null || items.length === 0) return null;

  const typeKey = async (item: AiKeyEntryItem) => {
    setWorking(true);
    try {
      // Windows' own key window: the key never passes through this page or the AI app.
      setMessage(await (await requireConnectorApi()).aiKeyEntryPrompt(item.requestId));
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setWorking(false);
      await reload();
    }
  };

  const takeOut = async (item: AiKeyEntryItem) => {
    setWorking(true);
    try {
      await (await requireConnectorApi()).agentRequestResolve(item.requestId, false, {});
      setMessage("Taken out. No key was saved.");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setWorking(false);
      await reload();
    }
  };

  return (
    <div className="dashboard-card warning-card ai-key-entry-card" data-help="AI apps never handle your keys. When one needs a key, Windows' own key window opens for you to type it, and the key goes straight into Code Hangar's key store.">
      <h3><KeyRound size={13} /> Keys AI apps asked you to type ({items.length})</h3>
      <small>
        When an AI app asks for a key, Windows&apos; own key window opens, naming the app and the address the key is
        sent to. If you closed it, open it again here. The key goes straight into Code Hangar&apos;s key store; the AI
        app never sees it and learns only that a key is saved.
      </small>
      {items.map((item) => (
        <div className="automation-agent-row" key={`ai-key-entry-${item.requestId}`}>
          <div>
            <strong>{aiKeyEntryLabel(item)}</strong>
            <small>asked by {item.appName}{item.address ? ` · sent only to ${item.address}` : ""}</small>
          </div>
          <button type="button" className="primary-button slim" disabled={working} onClick={() => void typeKey(item)} data-help="Opens Windows' own key window. The key goes from there straight into Code Hangar's key store.">
            Type the key…
          </button>
          <button type="button" className="secondary-button slim" disabled={working} onClick={() => void takeOut(item)} data-help="Closes this request. No key is saved.">
            Take out
          </button>
        </div>
      ))}
      {message ? <small className="muted" role="status">{message}</small> : null}
      {error ? <p className="scan-error" role="alert">{error}</p> : null}
    </div>
  );
}
