import { CheckCircle2 } from "lucide-react";
import type { AiProviderMode, GeneralAiOptionsView } from "../types";
import { AI_SOURCE_SHORT } from "./aiOptionCopy";

// AI Connector only (loaded with the lazy General AI settings card; the Local edition never
// loads it). Product contract: General AI's three
// options keep their own saved settings side by side, the person switches the active one with
// one click without typing a key or address again, and the online service's key stays saved,
// tied to the service it was saved for, while another option is active.

export const GENERAL_AI_OPTION_MODES = ["local", "api", "codex"] as const;
export type GeneralAiOptionMode = (typeof GENERAL_AI_OPTION_MODES)[number];

/** The saved details of one option, as `ai_general_options_get` returns them. */
function saved(view: GeneralAiOptionsView, mode: GeneralAiOptionMode) {
  return mode === "api" ? view.online : mode === "local" ? view.local : view.codex;
}

/** Whether an option has saved details, so one click can make it the one in use. */
export function generalAiOptionReady(view: GeneralAiOptionsView, mode: GeneralAiOptionMode): boolean {
  return saved(view, mode).baseUrl.trim() !== "";
}

function hostOf(address: string): string {
  try {
    return new URL(address.trim()).host || address.trim();
  } catch {
    return address.trim();
  }
}

/** One line under each option: where it goes, its model and, for the online service, its key. */
export function generalAiOptionSummary(view: GeneralAiOptionsView, mode: GeneralAiOptionMode): string {
  const option = saved(view, mode);
  if (!generalAiOptionReady(view, mode)) return "Not set up yet";
  const model = option.model.trim();
  if (mode === "codex") return model ? `Codex app · ${model}` : "Codex app · the model set in Codex";
  const where = mode === "api" ? (view.onlineHost ?? hostOf(option.baseUrl)) : hostOf(option.baseUrl);
  const parts = [where, model || "no model chosen"];
  if (mode === "api") parts.push(view.key.forOnlineService ? "key saved" : "no key for it yet");
  return parts.join(" · ");
}

/** "Saved for api.openai.com, used when you choose Online AI service." */
export function keySavedForNote(host: string, onlineInUse: boolean): string {
  return onlineInUse ? `Saved for ${host}.` : `Saved for ${host}, used when you choose ${AI_SOURCE_SHORT.api}.`;
}

/**
 * What the key section says about the saved key for the address on screen. The key is used only
 * for the service it was saved for: a key saved for another service, or by an earlier version
 * without one, is never sent until the person types the new key or confirms it's that service's.
 */
export function generalKeyState(view: GeneralAiOptionsView | null, screenAddress: string): {
  pill: "Saved" | "Needed" | "Not for this service";
  note: string | null;
  canUseSavedKeyFor: string | null;
  /** Saving a key for the address on screen replaces the key saved for this service: ask first. */
  replaces: string | null;
} {
  const screenHost = screenAddress.trim() ? hostOf(screenAddress) : "";
  if (!view || !view.key.saved) return { pill: "Needed", note: null, canUseSavedKeyFor: null, replaces: null };
  const savedFor = view.key.savedFor;
  const savedAddressOnScreen = view.onlineHost !== null && view.onlineHost === screenHost;
  if (view.key.forOnlineService && savedAddressOnScreen) {
    return { pill: "Saved", note: keySavedForNote(savedFor ?? screenHost, view.active === "api"), canUseSavedKeyFor: null, replaces: null };
  }
  const savedHosts = view.key.savedHosts ?? (savedFor ? [savedFor] : []);
  if (screenHost && savedHosts.includes(screenHost)) {
    return { pill: "Saved", note: `Saved for ${screenHost}. It's used once ${screenHost} is saved as the address.`, canUseSavedKeyFor: null, replaces: null };
  }
  const which = savedHosts.length > 0
    ? `Keys are saved for ${savedHosts.join(", ")}`
    : "A key is saved, but Code Hangar doesn't know which service it's for";
  const target = screenHost || "this address";
  return {
    pill: "Not for this service",
    note: `${which}, so ${savedHosts.length > 0 ? "none" : "it"} ${savedHosts.length > 0 ? "is" : "isn't"} sent to ${target}. Type the key for ${target}${savedAddressOnScreen ? ", or use the last saved key for it if it's that service's key" : ""}. Each service keeps its own key: saving one for ${target} keeps the others.`,
    canUseSavedKeyFor: savedAddressOnScreen ? view.onlineHost : null,
    // Only a key saved without a service is replaced.
    replaces: savedHosts.length > 0 ? null : "a service Code Hangar doesn't know"
  };
}

export function GeneralAiOptionSwitch({ view, busy, onUse }: { view: GeneralAiOptionsView; busy: boolean; onUse: (mode: AiProviderMode) => void }) {
  return (
    <div className="ai-section ai-option-switch" role="group" aria-label="General AI options">
      <p className="ai-section-head">Your options</p>
      <small className="muted">Each option keeps its own details, and the online service keeps its key. Switch with one click: nothing is typed again, and nothing is sent.</small>
      <ul className="ai-option-switch-list">
        {GENERAL_AI_OPTION_MODES.map((mode) => {
          const inUse = view.active === mode;
          const ready = generalAiOptionReady(view, mode);
          return (
            <li key={mode} className={inUse ? "in-use" : ready ? "" : "not-set-up"}>
              <div>
                <strong>{AI_SOURCE_SHORT[mode]}</strong>
                <small className="muted">{generalAiOptionSummary(view, mode)}</small>
              </div>
              {inUse ? (
                <span className="ai-status-pill on"><CheckCircle2 size={12} /> In use</span>
              ) : (
                <button
                  type="button"
                  className="secondary-button"
                  disabled={busy || !ready}
                  onClick={() => onUse(mode)}
                  data-help={ready ? `Makes ${AI_SOURCE_SHORT[mode]} the one Explain with AI and Second opinion use, with the details already saved for it. Nothing is typed again and nothing is sent.` : `${AI_SOURCE_SHORT[mode]} has no saved details yet. Choose it under Where answers come from, add its details, then press Test and save.`}
                >
                  Use
                </button>
              )}
            </li>
          );
        })}
      </ul>
      {view.active !== "off" ? (
        <button type="button" className="action-button subtle" disabled={busy} onClick={() => onUse("off")} data-help="Turns General AI off. Every option keeps its details and the online service keeps its key, so you can switch back with one click. Nothing is sent while it's off.">
          Turn off
        </button>
      ) : null}
    </div>
  );
}
