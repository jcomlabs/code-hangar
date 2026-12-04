import { useEffect, useId, useRef, useState, type Ref } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AI_PROVIDER_CHANGED_EVENT, AI_SETUP_REQUEST_EVENT, consumeJevSetupFocus, peekJevSetupFocus, peekSecondOpinionSetupSection, requestAiSetup } from "../aiTasks";
import { revealBelowStickyHeader } from "../learningSectionFocus";
import { CODEX_OPTION } from "./aiOptionCopy";
import { SuccessPulse } from "../ui";
import { KeysFromAi } from "./KeysFromAi";
import { Term } from "../Term";
import { ConceptHelp } from "../BeginnerHelp";
import { CONNECTOR_TERM_HELP } from "./connectorTermHelp";
import { readSecondOpinionOffer, rememberSecondOpinionOffer, SECOND_OPINION_OFFER_COPY, type SecondOpinionOffer } from "./secondOpinionOffer";

export const JEV_SAVED_PULSE = "Jev settings saved";

/** The brief tick next to Save Jev settings, the way other Settings saves confirm (SuccessPulse). */
export function JevSavedPulse({ nonce, onDone }: { nonce: number | null; onDone?: () => void }) {
  return <span className="settings-saved-slot">
    {nonce != null ? <SuccessPulse key={nonce} label={JEV_SAVED_PULSE} onDone={onDone} /> : null}
  </span>;
}

// Settings › AI assistance has two AI entries: General AI (set up above, for Explain with AI) and Jev (here).
// Second opinion asks the entry saved as its default, and the person can pick the other one
// each time they ask. Each entry keeps its own keys: Jev's keys are never used by General AI,
// and General AI's never by Jev, even when both use OpenRouter.
export type SecondOpinionSource = "off" | "jev" | "general";
export type JevRunsAt = "typesafe" | "openrouter" | "address";
export type JevConfig = { runsAt: JevRunsAt; address?: string; model?: string };
export type SecondOpinionConfig = { source: SecondOpinionSource; jev: JevConfig | null };
type KeySlot = "jev" | "jev_openrouter" | "jev_compatible";

const TYPESAFE_HOST = "api.typesafe.ai";
const SOURCES: readonly SecondOpinionSource[] = ["off", "jev", "general"];
const RUNS_AT: readonly JevRunsAt[] = ["typesafe", "openrouter", "address"];
/** The key slot for each place Jev runs. */
export const JEV_KEY_SLOT: Record<JevRunsAt, KeySlot> = { typesafe: "jev", openrouter: "jev_openrouter", address: "jev_compatible" };
/** Keys never cross entries (owner decision of 25 Sep): a key given for cheap Jev calls is never
 * charged for General AI, even when both use OpenRouter. */
export const JEV_OPENROUTER_KEY_NOTE = "This key is only ever used for Jev, never for General AI, so General AI can't run up charges on it. If General AI also uses OpenRouter, type a key there too.";
export { AI_PROVIDER_CHANGED_EVENT };

/** The words for each place Jev runs, shown next to its choice (Screen 11). */
export const JEV_RUNS_AT_COPY: Record<JevRunsAt, { label: string; detail: string }> = {
  typesafe: {
    label: "TypeSafe",
    detail: `Sends to TypeSafe over the internet (${TYPESAFE_HOST}) and asks for the latest Jev. Needs your TypeSafe key.`
  },
  openrouter: {
    label: "OpenRouter",
    detail: "Sends to OpenRouter over the internet, which passes it to TypeSafe's latest Jev. Needs an OpenRouter key saved for Jev; it's only ever used for Jev."
  },
  address: {
    label: "Another address",
    detail: "A Jev-compatible server you run on this PC or at an HTTPS address."
  }
};

/** A saved config as this version reads it: an unknown default or place loads as off / not set up. */
export function readSecondOpinionConfig(raw: unknown): SecondOpinionConfig {
  const value = (raw ?? {}) as { source?: unknown; jev?: { runsAt?: unknown; address?: unknown; model?: unknown } | null };
  const jev = value.jev && RUNS_AT.includes(value.jev.runsAt as JevRunsAt)
    ? { runsAt: value.jev.runsAt as JevRunsAt, address: typeof value.jev.address === "string" ? value.jev.address : "", model: typeof value.jev.model === "string" ? value.jev.model : "" }
    : null;
  const source = SOURCES.includes(value.source as SecondOpinionSource) ? value.source as SecondOpinionSource : "off";
  return { source: source === "jev" && !jev ? "off" : source, jev };
}

/** The Jev settings as saved: the two fixed places carry no address or model name. */
export function jevConfigToSave(runsAt: JevRunsAt, address: string, model: string): JevConfig {
  return runsAt === "address" ? { runsAt, address: address.trim(), model: model.trim() } : { runsAt };
}

/** Where General AI sends a second opinion, from General AI's own setting. */
export function explainAiDestination(ai: { mode: string; baseUrl: string } | null): string {
  if (!ai) return "Code Hangar couldn't read your General AI settings.";
  if (ai.mode === "off") return "General AI isn't set up yet, so it has nothing to ask.";
  if (ai.mode === "codex") return `General AI sends the findings to ${CODEX_OPTION.destination}.`;
  let host = ai.baseUrl;
  try { host = new URL(ai.baseUrl).host || ai.baseUrl; } catch { /* keep what was typed */ }
  return ai.mode === "local"
    ? `General AI sends the findings to the local AI model on your PC (${host}). Stays on this PC.`
    : `General AI sends the findings to ${host} over the internet, with General AI's own key.`;
}

/** The key box's placeholder for Jev at another address: that key is kept for one server
 * (https:// or http://, name and port), so it says whether one is saved for the server typed now. */
export function compatibleKeyPlaceholder(savedForThisServer: boolean, savedForAnotherServer: boolean): string {
  if (savedForThisServer) return "A key is saved for this server";
  if (savedForAnotherServer) return "Your saved key is for another server, so it isn't sent here";
  return "Leave empty if the server needs no key";
}

/** What Saving the default says. */
export function sourceSavedMessage(source: SecondOpinionSource): string {
  if (source === "off") return "Second opinion is off. Nothing will be sent.";
  return source === "jev"
    ? "Second opinion asks Jev unless you pick General AI when you ask. Nothing was sent."
    : "Second opinion asks General AI unless you pick Jev when you ask. Nothing was sent.";
}

export function DecisionProviderSettings({ keysAnchorRef, panelAnchorRef, onPanelFocus }: {
  /** Passed on to the keys card, so Settings can open on it while a key request waits. */
  keysAnchorRef?: Ref<HTMLElement>;
  panelAnchorRef?: (section: HTMLElement | null) => void;
  onPanelFocus?: () => void;
} = {}) {
  const [config, setConfig] = useState<SecondOpinionConfig | null>(null);
  const [draftSource, setDraftSource] = useState<SecondOpinionSource | null>(() => peekSecondOpinionSetupSection() === "jev" ? "jev" : null);
  const who = draftSource ?? config?.source ?? "off";
  // What was typed for Jev, kept while another place is picked.
  const [runsAt, setRunsAt] = useState<JevRunsAt | null>(null);
  const [address, setAddress] = useState("");
  const [model, setModel] = useState("");
  const [key, setKey] = useState("");
  const [keySaved, setKeySaved] = useState<Record<"jev" | "jev_openrouter", boolean>>({ jev: false, jev_openrouter: false });
  // Jev at another address keeps its key for one server: saved for the server typed now, or for any.
  const [hasCompatibleKey, setHasCompatibleKey] = useState(false);
  const [compatibleSlotHasKey, setCompatibleSlotHasKey] = useState(false);
  const [keysChanged, setKeysChanged] = useState(0);
  const [ai, setAi] = useState<{ mode: string; baseUrl: string } | null>(null);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  // The details line sits at the end of the card, far below the button: a tick next to the
  // button is what shows the save worked.
  const [jevSavedNonce, setJevSavedNonce] = useState<number | null>(null);
  // The first-time offer's remembered answer (secondOpinionOffer.ts): Not now can be undone here.
  const [offer, setOffer] = useState<SecondOpinionOffer | null>(() => readSecondOpinionOffer());
  const whoRef = useRef<HTMLSelectElement>(null);
  const sectionRef = useRef<HTMLElement>(null);
  const radioName = useId();
  useEffect(() => {
    let live = true;
    void Promise.all([
      invoke<unknown>("decision_provider_get"),
      invoke<boolean>("decision_provider_key_status", { slot: "jev" }),
      invoke<boolean>("decision_provider_key_status", { slot: "jev_openrouter" })
    ]).then(([raw, typesafeKey, openrouterKey]) => {
      if (!live) return;
      const saved = readSecondOpinionConfig(raw);
      setConfig(saved);
      setKeySaved({ jev: typesafeKey, jev_openrouter: openrouterKey });
      if (saved.jev) { setRunsAt(saved.jev.runsAt); setAddress(saved.jev.address ?? ""); setModel(saved.jev.model ?? ""); }
    }).catch(() => { if (live) setMessage("Couldn't load the Second opinion settings. Nothing was sent."); });
    return () => { live = false; };
  }, []);
  // Opened from "Set up Second opinion" in Review & clean: bring this card into view. Wait one
  // frame, like learningSectionFocus: the workspace resets its scroll after its children mount,
  // which would otherwise undo this. The request is cleared only when the scroll happens.
  useEffect(() => {
    let frame = 0;
    function focusPanel() {
      if (!peekJevSetupFocus()) return;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const section = sectionRef.current;
        const target = peekSecondOpinionSetupSection();
        if (!section?.isConnected || !consumeJevSetupFocus()) return;
        setDraftSource(target === "jev" ? "jev" : null);
        revealBelowStickyHeader(section);
        section.focus({ preventScroll: true });
      });
    }
    focusPanel();
    window.addEventListener(AI_SETUP_REQUEST_EVENT, focusPanel);
    return () => { cancelAnimationFrame(frame); window.removeEventListener(AI_SETUP_REQUEST_EVENT, focusPanel); };
  }, []);
  // Jev at another address keeps its key for one server (its origin), not for the address it was
  // typed with. Say whether one is saved for the server typed now, not the one saved last, and
  // keep a key saved for another server findable so it can be removed. Asked shortly after
  // typing stops.
  useEffect(() => {
    if (who !== "jev" || runsAt !== "address") return;
    let live = true;
    const typed = address.trim();
    const timer = window.setTimeout(() => {
      void Promise.all([
        typed ? invoke<boolean>("decision_provider_key_status", { slot: "jev_compatible", address: typed }) : Promise.resolve(false),
        invoke<boolean>("decision_provider_key_status", { slot: "jev_compatible" })
      ]).then(([forThisServer, forAnyServer]) => {
        if (!live) return;
        setHasCompatibleKey(forThisServer);
        setCompatibleSlotHasKey(forAnyServer);
      }, () => {
        if (live) setHasCompatibleKey(false);
      });
    }, 250);
    return () => { live = false; window.clearTimeout(timer); };
  }, [who, runsAt, address, keysChanged]);
  // General AI is set up on this same page, above this card. Its card announces every save
  // (AI_PROVIDER_CHANGED_EVENT), so the line below never shows a destination it no longer has.
  // No timer and no polling.
  useEffect(() => {
    let live = true;
    const refresh = () => {
      void invoke<{ mode: string; baseUrl: string }>("ai_provider_get").then(
        (next) => { if (live) setAi(next); },
        () => { if (live) setAi(null); }
      );
    };
    refresh();
    window.addEventListener(AI_PROVIDER_CHANGED_EVENT, refresh);
    return () => {
      live = false;
      window.removeEventListener(AI_PROVIDER_CHANGED_EVENT, refresh);
    };
  }, []);
  const generalMode = ai?.mode;
  const applyingGeneralOffer = useRef(false);
  // The first-time offer may have chosen General AI before its own settings existed.
  // Wait for both reads, regardless of which one finishes first.
  useEffect(() => {
    if (!config || config.source !== "off" || draftSource !== null || offer !== "general" || !generalMode || generalMode === "off") return;
    if (applyingGeneralOffer.current) return;
    applyingGeneralOffer.current = true;
    const chosen: SecondOpinionConfig = { source: "general", jev: config.jev };
    setBusy(true);
    void invoke("decision_provider_set", { config: chosen, key: null }).then(() => {
      setConfig(chosen);
      setMessage(sourceSavedMessage("general"));
    }, (error: unknown) => setMessage(String(error))).finally(() => { applyingGeneralOffer.current = false; setBusy(false); });
  }, [config, draftSource, offer, generalMode]);
  function chooseSource(source: SecondOpinionSource) {
    setDraftSource(source);
    setMessage("");
    setJevSavedNonce(null);
  }
  function chooseRunsAt(next: JevRunsAt) {
    setMessage("");
    // A key typed for one place is never sent to another.
    if (next !== runsAt) setKey("");
    setRunsAt(next);
  }
  function changeAddress(next: string) {
    if (key) {
      try { if (new URL(address).origin !== new URL(next).origin) setKey(""); }
      catch { setKey(""); }
    }
    setHasCompatibleKey(false);
    setAddress(next);
  }
  function rememberDefault(source: SecondOpinionSource) {
    const answered = source === "off" ? "not-now" : source;
    rememberSecondOpinionOffer(answered);
    setOffer(answered);
  }
  async function saveJev(makeDefault: boolean) {
    if (!config || !runsAt || !connectionReady || (makeDefault && !jevReady)) return;
    const jev = jevConfigToSave(runsAt, address, model);
    const slot = JEV_KEY_SLOT[runsAt];
    const typedKey = key.trim();
    const changed = config.jev?.runsAt !== runsAt
      || (config.jev.address ?? "") !== (jev.address ?? "")
      || (config.jev.model ?? "") !== (jev.model ?? "");
    const connection: SecondOpinionConfig = { source: config.source, jev };
    setBusy(true);
    setMessage("");
    try {
      // The host checks the destination and key together before writing any key. Keep the
      // previous default until the new connection and its credential have both been saved.
      if (changed || typedKey) {
        await invoke("decision_provider_set", { config: connection, key: typedKey || null });
      }
      if (typedKey) {
        try {
          await invoke("decision_provider_key_set", slot === "jev_compatible" ? { key: typedKey, slot, address: jev.address } : { key: typedKey, slot });
        } catch (error) {
          // A change of server must not leave an active Jev entry pointing at a failed setup.
          if (changed) {
            try { await invoke("decision_provider_set", { config, key: null }); }
            catch (restoreError) {
              setConfig(connection);
              setMessage(`Couldn't save the key or restore the previous Jev settings. ${String(error)} ${String(restoreError)} Nothing was sent.`);
              return;
            }
          }
          setMessage(`Couldn't save the Jev key. ${String(error)} Your previous settings are still in use. Nothing was sent.`);
          return;
        }
        setKey("");
        if (slot !== "jev_compatible") setKeySaved((saved) => ({ ...saved, [slot]: true }));
      }
      setConfig(connection);
      if (makeDefault && config.source !== "jev") {
        const next: SecondOpinionConfig = { source: "jev", jev };
        try { await invoke("decision_provider_set", { config: next, key: null }); }
        catch (error) {
          setMessage(`Jev settings saved. Couldn't change the default. ${String(error)} Nothing was sent.`);
          return;
        }
        setConfig(next);
      }
      if (makeDefault) rememberDefault("jev");
      // Choosing connection-only explicitly preserves Off, including after an earlier Jev offer.
      else if (config.source === "off" && offer === "jev") rememberDefault("off");
      setDraftSource(null);
      setJevSavedNonce(Date.now());
      setMessage(makeDefault || config.source === "jev"
        ? `Jev settings saved. ${sourceSavedMessage("jev")}`
        : config.source === "off"
          ? "Jev settings saved. Second opinion is still off. Nothing was sent."
          : jevReady ? "Jev settings saved. General AI is still the default. You can choose Jev for an individual request. Nothing was sent."
            : "Jev settings saved. General AI is still the default. Add the key before asking Jev. Nothing was sent.");
      if (!makeDefault && config.source !== "jev") whoRef.current?.focus();
    } catch (error) { setMessage(String(error)); } finally { setKeysChanged((n) => n + 1); setBusy(false); }
  }
  async function saveSource(source: "off" | "general") {
    if (!config || (source === "general" && (!ai || ai.mode === "off"))) return;
    setBusy(true);
    try {
      const next: SecondOpinionConfig = { source, jev: config.jev };
      if (config.source !== source) await invoke("decision_provider_set", { config: next, key: null });
      setConfig(next);
      rememberDefault(source);
      setKey("");
      setRunsAt(config.jev?.runsAt ?? null);
      setAddress(config.jev?.address ?? "");
      setModel(config.jev?.model ?? "");
      setDraftSource(null);
      setMessage(sourceSavedMessage(source));
    } catch (error) { setMessage(String(error)); } finally { setBusy(false); }
  }
  async function removeKey(slot: KeySlot) {
    setBusy(true);
    try {
      await invoke("decision_provider_key_clear", { slot });
      if (slot === "jev_compatible") { setHasCompatibleKey(false); setCompatibleSlotHasKey(false); }
      else setKeySaved((saved) => ({ ...saved, [slot]: false }));
      setKey("");
      setMessage(slot === "jev" ? "TypeSafe key for Jev removed. Your other keys are unchanged."
        : slot === "jev_openrouter" ? "OpenRouter key for Jev removed. Your other keys, including any General AI key, are unchanged."
          : "Key for the Jev-compatible server removed. Your other keys are unchanged.");
    } catch (error) { setMessage(String(error)); } finally { setKeysChanged((n) => n + 1); setBusy(false); }
  }
  const connectionReady = Boolean(runsAt && (runsAt !== "address" || address.trim()));
  const jevReady = runsAt === "address" ? connectionReady
    : Boolean(runsAt && (key.trim() || keySaved[runsAt === "typesafe" ? "jev" : "jev_openrouter"]));
  const sourceLabel = { off: "Off", jev: "Jev", general: "General AI" };
  return <>
  {/* Keys an AI set up for the person (Credential Manager or a connected app); shown only when one waits. */}
  <KeysFromAi anchorRef={keysAnchorRef} />
  <section id="learning-second-opinion" ref={(section) => { sectionRef.current = section; panelAnchorRef?.(section); }} tabIndex={-1} onFocus={onPanelFocus} className="settings-card" aria-label="Second opinion">
    <div className="heading-with-help"><h3>Second opinion</h3><ConceptHelp concept="secondOpinion" /></div>
    <label data-help="Choose which AI answers by default. You can pick the other one each time you ask.">Who answers? <select ref={whoRef} disabled={busy || !config} value={who} onChange={(event) => chooseSource(event.target.value as SecondOpinionSource)}>
      <option value="off">Off (nothing is sent)</option>
      <option value="jev">Jev</option>
      <option value="general">General AI</option>
    </select></label>
    <p>In Review &amp; clean, a <Term help={CONNECTOR_TERM_HELP.secondOpinion}>second opinion</Term> reads the <Term help={CONNECTOR_TERM_HELP.findings}>findings</Term> before you remove files and answers Yes, No or &ldquo;Check this yourself&rdquo;. It never moves or deletes files or completes the final confirmation. For a <Term help={CONNECTOR_TERM_HELP.linkHold}>link hold</Term>, an AI answer is advice only and cannot pass the hold. You review the warning, make that local choice yourself and still confirm the action.</p>
    {who !== "off" ? <p className="muted">You can pick the other one each time you ask. You see the request before sending it. If the one you ask can&apos;t answer, no other AI is asked.</p> : null}
    {config && who !== config.source ? <p className="muted">Current default: {sourceLabel[config.source]}.</p> : null}
    {who === "jev" ? <>
      <fieldset className="removed-notes-choice" disabled={busy || !config}>
        <legend>Where Jev runs</legend>
        {RUNS_AT.map((option) => <label key={option} className="toggle-row" data-help={JEV_RUNS_AT_COPY[option].detail}>
          <input type="radio" name={radioName} value={option} checked={runsAt === option} onChange={() => chooseRunsAt(option)} />
          <span><strong>{JEV_RUNS_AT_COPY[option].label}</strong><small>{JEV_RUNS_AT_COPY[option].detail}</small></span>
        </label>)}
      </fieldset>
      <ConceptHelp concept="jev" />
      {runsAt === "typesafe" ? <>
        <label data-help="Jev at TypeSafe uses its own key, separate from your other keys. Saving keeps it in Windows Credential Manager.">TypeSafe key <input type="password" autoComplete="off" disabled={busy} value={key} onChange={(event) => setKey(event.target.value)} placeholder={keySaved.jev ? "A TypeSafe key is saved" : "Paste your TypeSafe key"} /></label>
        <p className="muted">Saved in Windows Credential Manager, separate from your other keys. Saving sends nothing.</p>
      </> : null}
      {runsAt === "openrouter" ? <>
        <label data-help="Jev at OpenRouter uses its own key. General AI never uses it, even if General AI also uses OpenRouter; that one has its own key. Saving keeps it in Windows Credential Manager.">OpenRouter key for Jev <input type="password" autoComplete="off" disabled={busy} value={key} onChange={(event) => setKey(event.target.value)} placeholder={keySaved.jev_openrouter ? "An OpenRouter key for Jev is saved" : "Paste your OpenRouter key"} /></label>
        <p className="muted">{JEV_OPENROUTER_KEY_NOTE} Saved in Windows Credential Manager and sent only to OpenRouter. Saving sends nothing.</p>
      </> : null}
      {runsAt === "address" ? <>
        <p>Code Hangar adds /v1/systemone to the address. Answers from this server show its name and the model it used, not &ldquo;Jev&rdquo;.</p>
        <label data-help="The server's address. An address on another computer must start with https://. http:// is allowed only for an address on this PC, such as http://127.0.0.1:8080.">Address <input disabled={busy} value={address} onChange={(event) => changeAddress(event.target.value)} placeholder="https://… or http://127.0.0.1:8080" spellCheck={false} autoComplete="off" /></label>
        <label data-help="Only if your server needs one. It's kept for this server only (the same https:// or http://, server name and port). If you point the address at another server, Code Hangar won't send it there; another path on the same server still gets it.">Key (optional, kept for this server only) <input type="password" autoComplete="off" disabled={busy} value={key} onChange={(event) => setKey(event.target.value)} placeholder={compatibleKeyPlaceholder(hasCompatibleKey, compatibleSlotHasKey)} /></label>
        <label data-help="Only if your server needs a particular model name. Leave it empty to ask for jev-latest, the name Jev-compatible servers accept.">Model name (optional; left empty, it asks for jev-latest) <input disabled={busy} value={model} onChange={(event) => setModel(event.target.value)} placeholder="jev-latest" spellCheck={false} autoComplete="off" /></label>
        <p className="muted">The key is saved in Windows Credential Manager, separate from your other keys, and sent only to the server it was saved for. Saving sends nothing.</p>
      </> : null}
      {runsAt && !jevReady ? <p className="muted">{runsAt === "address" ? "Enter the server address to save." : `Enter your ${JEV_RUNS_AT_COPY[runsAt].label} key to make Jev the default.`}</p> : null}
      {runsAt === "typesafe" && keySaved.jev ? <button className="secondary-button" type="button" disabled={busy} onClick={() => void removeKey("jev")} data-help="Removes the saved TypeSafe key for Jev from this PC. Your other keys stay.">Remove TypeSafe key</button> : null}
      {runsAt === "openrouter" && keySaved.jev_openrouter ? <button className="secondary-button" type="button" disabled={busy} onClick={() => void removeKey("jev_openrouter")} data-help="Removes the saved OpenRouter key for Jev from this PC. Your other keys stay, including any General AI key.">Remove OpenRouter key for Jev</button> : null}
      {runsAt === "address" && compatibleSlotHasKey ? <button className="secondary-button" type="button" disabled={busy} onClick={() => void removeKey("jev_compatible")} data-help="Removes the saved key for the Jev-compatible server from this PC, whichever server it was saved for. Your other keys stay.">{hasCompatibleKey ? "Remove this server's key" : "Remove the key saved for another server"}</button> : null}
    </> : null}
    {who === "general" ? <>
      <p>{explainAiDestination(ai)}</p>
      {ai?.mode === "off" ? <button className="secondary-button" type="button" onClick={() => requestAiSetup("provider")} data-help="Opens the General AI setup above. Nothing is sent.">Set up General AI</button> : null}
    </> : null}
    {config && who === "jev" && config.source === "jev" ? <button className="primary-button" type="button" disabled={busy || !jevReady} onClick={() => void saveJev(true)}>Save Jev settings</button> : null}
    {config && (who !== config.source || (who === "off" && offer !== "not-now")) ? <button className="primary-button" type="button"
      disabled={busy || (who === "jev" && !jevReady) || (who === "general" && (!ai || ai.mode === "off"))}
      onClick={() => void (who === "jev" ? saveJev(true) : saveSource(who))} data-help={who === "off" && config.source === "off" ? "Second opinion is already off. This only stops Code Hangar offering it when you remove files; Offer a second opinion again brings the offer back. Nothing is sent." : "Saves the selected default and any Jev connection you entered. Nothing is sent."}>{who === "off" && config.source === "off" ? "Don't offer again" : "Save default"}</button> : null}
    {who === "jev" && config && config.source !== "jev" ? <button className="secondary-button" type="button" disabled={busy || !connectionReady} onClick={() => void saveJev(false)} data-help={config.source === "off" ? `Saves the Jev connection only. Second opinion stays off${offer === "jev" ? " and Code Hangar won't offer it again" : ""}; choose Save default to use Jev. Nothing is sent.` : "Saves the Jev connection and keeps the current default. Nothing is sent."}>Save connection only</button> : null}
    {who === "jev" && config?.source === "off" ? <p className="muted">{offer === "jev" ? "Save connection only keeps Second opinion off and Code Hangar won't offer it again. Save default makes Jev answer." : "Save connection only keeps Second opinion off. Save default makes Jev answer."}</p> : null}
    <JevSavedPulse nonce={jevSavedNonce} onDone={() => setJevSavedNonce(null)} />
    {who === "off" && config?.source === "off" && offer === "not-now" ? <button className="secondary-button" type="button" disabled={busy} onClick={() => { rememberSecondOpinionOffer(null); setOffer(null); setMessage("Code Hangar will offer a second opinion the next time you remove files. Nothing was sent."); }} data-help="The next time you delete or move files, delete permanently in Recovery or remove a project from AI apps' lists, Code Hangar asks again whether you want a second opinion.">{SECOND_OPINION_OFFER_COPY.askAgain}</button> : null}
    {message ? <p role="status">{message}</p> : null}
  </section>
  </>;
}
