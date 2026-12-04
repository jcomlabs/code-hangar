import { useCallback, useEffect, useState, type Ref } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AI_SOURCE_SHORT } from "./aiOptionCopy";

// Keys set up by an AI working for the person, never shown: a key an AI saved in Windows
// Credential Manager under an agreed name is offered here, and used only when the person clicks
// Use this key (and confirms again when it replaces a saved key).
// A connected AI app can no longer send a key to Code Hangar (request_key_save was retired on
// 31 Oct 2026): it asks, and the person types the key in Windows' own key window
// (AiKeyEntryCard.tsx), so the app never sees it.
// A key that would replace a saved one says so, and a General AI key names the online service it
// would be sent to (its saved online service, even while another General AI option is in use);
// the answer carries both back, so nothing else can be saved by it.
// Loaded only with the Jev and Second opinion settings card, which the Local edition never loads.

export interface FoundImport { entry: string; label: string; target: string; replacesSavedKey: boolean; destination: string | null; usedNow: boolean; unavailable: string | null }

export const KEYS_FROM_AI_COPY = {
  importHeading: "Keys found in Windows Credential Manager",
  useKey: "Use this key",
  replaceKey: "Yes, replace the key",
  notNow: "Not now",
  removeIt: "Removal instructions",
  cancel: "Cancel"
} as const;

/** "A key for Jev at OpenRouter was found in Windows Credential Manager. Use it?" */
export function keyFoundQuestion(found: Pick<FoundImport, "label">): string {
  return `A key for ${found.label} was found in Windows Credential Manager. Use it?`;
}

/** "This replaces the key already saved for Jev at TypeSafe." */
export function replacesNotice(label: string): string {
  return `This replaces the key already saved for ${label}.`;
}

/**
 * Where a General AI key goes: its saved online service. While another General AI option is in
 * use, the key is still saved for that service and used when the
 * person chooses it: "Saved for api.openai.com, used when you choose Online AI service."
 */
export function destinationNotice(destination: string, usedNow = true): string {
  return usedNow
    ? `It's sent only to ${destination}, the online service General AI uses now.`
    : `Saved for ${destination}, used when you choose ${AI_SOURCE_SHORT.api}. It's sent only to ${destination}.`;
}

/** What goes under the question: where the key is used, and what it replaces. Never the key. */
export function keyFoundDetails(found: Pick<FoundImport, "label" | "replacesSavedKey" | "destination"> & Partial<Pick<FoundImport, "usedNow">>): string {
  const parts = [`The key isn't shown. It's used only for ${found.label}.`];
  if (found.destination) parts.push(destinationNotice(found.destination, found.usedNow ?? true));
  if (found.replacesSavedKey) parts.push(replacesNotice(found.label));
  return parts.join(" ");
}

/** The second confirmation for a found key that would replace the saved one. */
export function keyFoundReplaceConfirmation(found: Pick<FoundImport, "label" | "destination"> & Partial<Pick<FoundImport, "usedNow">>): string {
  const where = found.destination ? ` ${destinationNotice(found.destination, found.usedNow ?? true)}` : "";
  return `Replace the key saved for ${found.label} with the one found in Windows Credential Manager? The saved key is overwritten and can't be brought back.${where}`;
}

/** What the person was shown, sent back with their answer so only that can be saved. */
export function keyAnswer(item: Pick<FoundImport, "replacesSavedKey" | "destination">): { replaceConfirmed: boolean; destination: string | null } {
  return { replaceConfirmed: item.replacesSavedKey, destination: item.destination };
}

/** The id of this card, so Settings can open straight on it. */
export const KEYS_FROM_AI_ANCHOR_ID = "keys-from-ai";

export function KeysFromAi({ anchorRef }: {
  /** Lets Settings scroll to this card and focus it. */
  anchorRef?: Ref<HTMLElement>;
} = {}) {
  const [found, setFound] = useState<FoundImport[]>([]);
  const [hidden, setHidden] = useState<string[]>([]);
  const [replacing, setReplacing] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const refresh = useCallback(async () => {
    setFound(await invoke<FoundImport[]>("key_import_found").catch(() => []));
  }, []);
  // Read when the card opens and whenever the window comes back to the front (an AI working
  // for the person usually does this in another window). No timer of its own.
  useEffect(() => {
    void refresh();
    const again = () => void refresh();
    window.addEventListener("focus", again);
    return () => window.removeEventListener("focus", again);
  }, [refresh]);
  async function run(task: () => Promise<string>) {
    setBusy(true);
    try { setMessage(await task()); } catch (error) { setMessage(String(error)); } finally { setBusy(false); setReplacing(null); await refresh(); }
  }
  const acceptFound = (item: FoundImport) => run(() => invoke<string>("key_import_accept", { entry: item.entry, ...keyAnswer(item) }));
  const shownImports = found.filter((item) => !hidden.includes(item.entry));
  if (shownImports.length === 0 && !message) return null;
  return <section ref={anchorRef} id={KEYS_FROM_AI_ANCHOR_ID} tabIndex={-1} className="settings-card" aria-label="Keys from AI">
    {shownImports.length > 0 ? <>
      <h3>{KEYS_FROM_AI_COPY.importHeading}</h3>
      {shownImports.map((item) => <div key={item.entry} className="jev-off-card" role="group" aria-label={item.label}>
        <p>{keyFoundQuestion(item)} {keyFoundDetails(item)}</p>
        {item.unavailable ? <p role="note">{item.unavailable}</p> : null}
        {replacing === item.entry ? <>
          <p role="alert"><strong>{keyFoundReplaceConfirmation(item)}</strong></p>
          <button className="secondary-button" type="button" disabled={busy} onClick={() => void acceptFound(item)} data-help={`Second confirmation: replaces the saved key for ${item.label} with this one.`}>{KEYS_FROM_AI_COPY.replaceKey}</button>
          <button className="secondary-button" type="button" disabled={busy} onClick={() => setReplacing(null)} data-help="Goes back without saving. The key keeps waiting in Windows Credential Manager.">{KEYS_FROM_AI_COPY.cancel}</button>
        </> : <>
          <button className="secondary-button" type="button" disabled={busy || Boolean(item.unavailable)} onClick={() => item.replacesSavedKey ? setReplacing(item.entry) : void acceptFound(item)} data-help={item.replacesSavedKey ? `First confirmation. You confirm once more before the saved key for ${item.label} is replaced.` : `Saves this key for ${item.label} only, the same way as typing it in, and checks that it was saved. The copy waiting in Windows Credential Manager (${item.target}) is left for you to remove. Nothing is sent.`}>{KEYS_FROM_AI_COPY.useKey}</button>
          <button className="secondary-button" type="button" disabled={busy} onClick={() => setHidden((list) => [...list, item.entry])} data-help="Leaves the key where it is and asks again next time. Nothing is saved.">{KEYS_FROM_AI_COPY.notNow}</button>
          <button className="secondary-button" type="button" disabled={busy} onClick={() => void run(() => invoke<string>("key_import_discard", { entry: item.entry }))} data-help={`Shows where the waiting copy is in Windows Credential Manager (${item.target}) so you can remove it yourself. Code Hangar doesn't delete it, in case another program replaced it.`}>{KEYS_FROM_AI_COPY.removeIt}</button>
        </>}
      </div>)}
    </> : null}
    {message ? <p role="status">{message}</p> : null}
  </section>;
}
