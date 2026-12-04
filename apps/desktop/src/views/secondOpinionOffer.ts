// The first-time Second opinion offer (AI Connector only). The
// first time a person reaches one of the four removal decisions (Delete and Move in Review &
// clean, Delete permanently in Recovery, removing a project from AI apps' lists) while Second
// opinion was never set, a small card asks whether they want one. The answer is remembered on
// this PC, and Settings › AI assistance can change it. It is advice only: nothing here ever
// changes, blocks or enables the removal itself.

// Loaded only from DecisionProviderReview and DecisionProviderSettings, which the Local edition
// never loads.

import type { AiSetupSection } from "../aiTasks";

/** What the person answered: an entry (it may still need setting up), or Not now. */
export type SecondOpinionOffer = "jev" | "general" | "not-now";

export const SECOND_OPINION_OFFER_STORAGE_KEY = "codehangar.secondOpinionOffer.v1";

export const SECOND_OPINION_OFFER_COPY = {
  question: "Want a second opinion before removing files? It's advice only.",
  detail: "Jev or General AI reads what Code Hangar found and answers Yes, No or Check this yourself. Nothing is sent until you see the request and press Send. Your choice doesn't change what you're removing.",
  useJev: "Use Jev",
  useGeneral: "Use General AI",
  notNow: "Not now",
  useJevHelp: "Second opinion will ask Jev. If Jev isn't set up yet, Code Hangar shows where to set it up. You stay here, and nothing is sent.",
  useGeneralHelp: "Second opinion will ask General AI, the AI you set up for Explain with AI. If it isn't set up yet, Code Hangar shows where to set it up. You stay here, and nothing is sent.",
  notNowHelp: "Code Hangar won't ask again. You can turn it on in Settings › AI assistance › Second opinion.",
  notNowLine: "Second opinion is off. You can turn it on in Settings › AI assistance › Second opinion.",
  askAgain: "Offer a second opinion again"
} as const;

/** What the setup step says when the chosen entry still needs setting up. */
export function secondOpinionFinishSetup(entry: "jev" | "general"): string {
  return entry === "jev"
    ? "You chose Jev for a second opinion. In Settings › AI assistance › Second opinion, choose Jev to see Where Jev runs, then return here to ask. Nothing was sent."
    : "You chose General AI for a second opinion. Open Settings › AI assistance › Set up Explain with AI, then return here to ask. Nothing was sent.";
}

/**
 * The same step inside a dialog (Delete, Delete permanently, Remove…): the person stays in the
 * dialog, so the line says where to go once they're done here.
 */
export function secondOpinionSetUpLater(entry: "jev" | "general"): string {
  const name = entry === "jev" ? "Jev" : "General AI";
  return `You chose ${name} for a second opinion. ${secondOpinionSetUpWhenDone(entry === "jev" ? "jev" : "provider")}`;
}

/** Shown instead of opening Settings behind a dialog that can't be closed from here. */
export function secondOpinionSetUpWhenDone(section: AiSetupSection): string {
  const path = section === "provider" ? "Set up Explain with AI" : "Second opinion";
  const choice = section === "jev" ? " Choose Jev under Who answers? to see its connection settings." : "";
  return `When you're done here, open Settings › AI assistance › ${path}.${choice} Nothing was sent.`;
}

/** "Set up Jev" → "Close this and set up Jev": the button says it closes the dialog first. */
export function secondOpinionCloseAndSetUpLabel(label: string): string {
  return `Close this and ${label.charAt(0).toLowerCase()}${label.slice(1)}`;
}

export const SECOND_OPINION_CLOSE_AND_SET_UP_HELP = "Closes this window first. Nothing is removed and nothing is sent; you can open it again later. Then Settings › AI assistance opens.";

/**
 * What a Set up button does. Outside a dialog it opens Settings. Inside one, opening Settings
 * would change the page behind the dialog, out of reach: with the dialog's own close action it
 * closes the dialog first (the button says so), and without it it only says where to go.
 */
export type SecondOpinionSetupRoute = "open" | "close-then-open" | "stay";

export function secondOpinionSetupRoute(inDialog: boolean, canCloseDialog: boolean): SecondOpinionSetupRoute {
  if (!inDialog) return "open";
  return canCloseDialog ? "close-then-open" : "stay";
}

/** Runs a Set up button's route. Returns the line to show when the person stays in the dialog. */
export function runSecondOpinionSetup(
  route: SecondOpinionSetupRoute,
  section: AiSetupSection,
  actions: { closeDialog: (() => boolean) | null; openSetup: () => void }
): string | null {
  if (route === "stay") return secondOpinionSetUpWhenDone(section);
  // The dialog didn't close (a removal is running): Settings never opens behind it.
  if (route === "close-then-open" && !actions.closeDialog?.()) return secondOpinionSetUpWhenDone(section);
  actions.openSetup();
  return null;
}

function storage(): Storage | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}

/** The remembered answer, or null when the offer was never answered (or can't be read). */
export function readSecondOpinionOffer(store: Pick<Storage, "getItem"> | null = storage()): SecondOpinionOffer | null {
  try {
    const value = store?.getItem(SECOND_OPINION_OFFER_STORAGE_KEY);
    return value === "jev" || value === "general" || value === "not-now" ? value : null;
  } catch {
    return null;
  }
}

/** Remember an answer; null forgets it, so the offer is shown again. */
export function rememberSecondOpinionOffer(offer: SecondOpinionOffer | null, store: Pick<Storage, "setItem" | "removeItem"> | null = storage()): void {
  try {
    if (offer) store?.setItem(SECOND_OPINION_OFFER_STORAGE_KEY, offer);
    else store?.removeItem(SECOND_OPINION_OFFER_STORAGE_KEY);
  } catch {
    // Browser storage can be unavailable; the offer is then simply shown again next time.
  }
}

/** The removal decisions (Delete when a link keeps every file is Delete too, owner decision of
 *  25 Sep). The cleanup check itself isn't a decision, so it never offers. */
export const SECOND_OPINION_DECISIONS = ["reviewDelete", "reviewDeleteLinks", "reviewMove", "recoveryDelete", "appListRemoval"] as const;

export type SecondOpinionOfferView =
  /** Ask the question with the three buttons. */
  | { kind: "offer" }
  /** The person chose an entry that still needs setting up. */
  | { kind: "finish-setup"; entry: "jev" | "general" }
  /** The chosen entry is ready now: save it as the default, then ask as usual. */
  | { kind: "apply"; entry: "jev" | "general" }
  /** Not now: one quiet line, no question. */
  | { kind: "quiet" }
  /** The usual "Second opinion is off" card. */
  | { kind: "off-card" };

/**
 * What an off Second opinion shows at `place`. Only used while the saved default is off: once a
 * default is saved, the usual ask is shown and the offer never appears again.
 */
export function secondOpinionOfferView(
  place: string,
  offer: SecondOpinionOffer | null,
  ready: { jev: boolean; general: boolean }
): SecondOpinionOfferView {
  if (!(SECOND_OPINION_DECISIONS as readonly string[]).includes(place)) return { kind: "off-card" };
  if (offer === null) return { kind: "offer" };
  if (offer === "not-now") return { kind: "quiet" };
  return ready[offer] ? { kind: "apply", entry: offer } : { kind: "finish-setup", entry: offer };
}
