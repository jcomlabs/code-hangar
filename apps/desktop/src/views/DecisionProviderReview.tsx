import { useContext, useEffect, useId, useRef, useState, type MouseEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { requestAiSetup, type AiSetupSection } from "../aiTasks";
import { useRunningTask } from "../runningTasks";
import { BackendMessageDetails } from "../BackendMessageDetails";
import { CODEX_OPTION } from "./aiOptionCopy";
import { DialogCloseContext } from "./dialogCloseContext";
import { Term } from "../Term";
import { CONNECTOR_TERM_HELP } from "./connectorTermHelp";
import {
  readSecondOpinionOffer,
  rememberSecondOpinionOffer,
  runSecondOpinionSetup,
  SECOND_OPINION_CLOSE_AND_SET_UP_HELP,
  SECOND_OPINION_OFFER_COPY,
  secondOpinionCloseAndSetUpLabel,
  secondOpinionFinishSetup,
  secondOpinionOfferView,
  secondOpinionSetUpLater,
  secondOpinionSetupRoute,
  type SecondOpinionOfferView
} from "./secondOpinionOffer";
import type { UnlistedInclude } from "../types";

type Source = "jev" | "jev_openrouter" | "jev_compatible" | "explain_ai";
interface Disclosure { url: string; requestBody: string; transport: string; evidenceFingerprint: string; source: Source; answeredBy: string; destination: string }
interface Advice { source: Source; answeredBy: string; model: string; choice: "yes" | "no" | "needs_user_review"; nextAction: string; reason?: string | null; limitations: string[]; blockers: string[]; evidenceFingerprint: string }
type SetupState = "checking" | "off" | "on" | "unknown" | "ai-off";
/** The AI entry asked this time: the saved default, or the other one picked for this ask. */
export type AskEntry = "jev" | "general";

/**
 * Where the person asks from (hangar_api::DecisionContext). The backend picks the fixed
 * question and the evidence from it; the same place goes to preview, send and Stop.
 */
export type DecisionContext =
  | { kind: "cleanupCheck"; planJobId: string }
  | { kind: "reviewDelete"; planJobId: string; mode: "backupThenDelete" | "recycleBin" | "noBackup"; unlisted?: UnlistedInclude }
  | { kind: "reviewDeleteLinks"; planJobId: string; mode: "backupThenDelete" | "recycleBin" | "noBackup"; unlisted?: UnlistedInclude }
  | { kind: "reviewMove"; planJobId: string }
  | { kind: "recoveryDelete"; previewId: string; digest: string; groupId: string }
  | { kind: "appListRemoval"; projectId: number; fromHangar: boolean };
type Place = DecisionContext["kind"];

/** The IPC arguments naming the place: a context, or a cleanup check by its plan job. */
export function secondOpinionPlace(planJobId: string | null | undefined, context?: DecisionContext | null): { context: DecisionContext } | { planJobId: string } | null {
  if (context) return { context };
  return planJobId ? { planJobId } : null;
}

/**
 * The entries this ask can use, from the saved settings and Explain with AI's setup. Off
 * refuses both (nothing is offered); an entry that isn't set up is never swapped for the
 * other one without the person picking it.
 */
export function secondOpinionEntries(
  config: { source?: string; jev?: { runsAt?: string } | null } | null,
  generalOn: boolean
): { setup: SetupState; jev: Source | null; general: boolean; initial: AskEntry | null } {
  const runsAt = config?.jev?.runsAt;
  const jev: Source | null = runsAt === "typesafe" ? "jev" : runsAt === "openrouter" ? "jev_openrouter" : runsAt === "address" ? "jev_compatible" : null;
  const saved = config?.source;
  if (saved !== "jev" && saved !== "general") return { setup: "off", jev: null, general: false, initial: null };
  if (saved === "jev" && !jev) return { setup: "off", jev: null, general: false, initial: null };
  if (saved === "general" && !generalOn && !jev) return { setup: "ai-off", jev: null, general: false, initial: null };
  const initial: AskEntry = saved === "jev" ? "jev" : generalOn ? "general" : "jev";
  return { setup: "on", jev, general: generalOn, initial };
}

const PLACE_COPY: Record<Place, { about: string; reads: string; request: string; fallback: string }> = {
  cleanupCheck: {
    about: "this cleanup check",
    reads: "this cleanup check's findings",
    request: "from this cleanup check (file and folder names, kinds and sizes)",
    fallback: "The findings from this cleanup check, exactly as shown below. No file contents."
  },
  reviewDelete: {
    about: "deleting these files",
    reads: "this cleanup check's findings and the way to delete you picked",
    request: "from this cleanup check and the way to delete you picked (file and folder names, kinds and sizes)",
    fallback: "The findings from this cleanup check and the way to delete you picked, exactly as shown below. No file contents."
  },
  reviewDeleteLinks: {
    about: "deleting these files while the link stays",
    reads: "this cleanup check's findings, the way to delete you picked and where the link points (never its name or path)",
    request: "from this cleanup check, the way to delete you picked and where the link points (file and folder names, kinds and sizes; never the link's name or path)",
    fallback: "The findings from this cleanup check, the way to delete you picked and where the link points, exactly as shown below. No file contents."
  },
  reviewMove: {
    about: "moving these files",
    reads: "this cleanup check's findings and the move",
    request: "from this cleanup check and the move (file and folder names, kinds and sizes)",
    fallback: "The findings from this cleanup check and the move, exactly as shown below. No file contents."
  },
  recoveryDelete: {
    about: "deleting these files for good",
    // The findings name what was moved (never a private or protected one), so the copy says names.
    reads: "the names, counts and sizes of this delete in Recovery",
    request: "about this delete in Recovery (names of what was moved, counts and sizes)",
    fallback: "The names, counts and sizes of this delete in Recovery, exactly as shown below. No file contents."
  },
  appListRemoval: {
    about: "removing this project from your AI apps",
    reads: "a few facts about this project, never its name or folder",
    request: "about this project (which AI apps list it and how recently it was used; never its name or folder)",
    fallback: "A few facts about this project, exactly as shown below. Never its name, its folder or any file contents."
  }
};

// Second opinion asks one of two AI entries: Jev (at TypeSafe, at
// OpenRouter or at another address) or General AI. Each names itself on the send button and in
// the answer, so the person always knows who answered.
const SOURCE_COPY: Record<Source, { name: string; send: string; waiting: string; about: string }> = {
  jev: {
    name: "Jev",
    send: "Send to Jev",
    waiting: "Waiting for Jev… It gives up after 30 seconds.",
    about: "Jev is an online service from TypeSafe, with its own key."
  },
  jev_openrouter: {
    name: "Jev",
    send: "Send to Jev",
    waiting: "Waiting for Jev through OpenRouter… It gives up after 30 seconds.",
    about: "Jev is TypeSafe's service, reached through OpenRouter with the OpenRouter key you saved for Jev."
  },
  jev_compatible: {
    name: "the Jev-compatible service",
    send: "Send to the Jev-compatible service",
    waiting: "Waiting for the Jev-compatible service… It gives up after 30 seconds.",
    about: "The service at the address you chose must answer the way Jev does: Yes, No or Check this yourself."
  },
  explain_ai: {
    name: "General AI",
    send: "Send to General AI",
    waiting: "Waiting for General AI… It gives up after 2 minutes.",
    about: "General AI is the AI you set up for Explain with AI. It must answer Yes, No or Check this yourself; any other answer is ignored."
  }
};
const ANSWER_TEXT: Record<Advice["choice"], string> = {
  yes: "Yes, removing this looks supported (advice only)",
  no: "No, keep it and look closer",
  needs_user_review: "Check this yourself"
};
// The next step for each place. Every one leaves the choice, the tick and the button to the
// person: an answer never picks a way to delete, ticks a box or turns a button on.
const ANSWER_NEXT_STEP: Record<Place, Record<Advice["choice"], string>> = {
  cleanupCheck: {
    yes: "Next: if Code Hangar's own findings agree, choose how to delete these files, or back them up and move them to a recovery folder.",
    no: "Next: keep these files. Read Things to look at in this cleanup check before you decide anything.",
    needs_user_review: "Next: read this cleanup check's findings yourself before you delete, back up or move anything."
  },
  reviewDelete: {
    yes: "Next: if Code Hangar's own findings agree, you can go on below. You still choose and confirm the delete yourself.",
    no: "Next: keep these files. Press Cancel and read Things to look at in this cleanup check before you decide anything.",
    needs_user_review: "Next: read this cleanup check's findings yourself before you delete anything."
  },
  reviewDeleteLinks: {
    yes: "Next: if Code Hangar's own findings agree, you can choose below to delete every file here except the link. You still confirm the delete yourself.",
    no: "Next: keep these files. Every file here stays, and so does the link.",
    needs_user_review: "Next: every file here stays. Look at the link and the files yourself before you decide anything."
  },
  reviewMove: {
    yes: "Next: if Code Hangar's own findings agree, you can confirm the move yourself.",
    no: "Next: keep these files in the project. Press Cancel and read Things to look at in this cleanup check.",
    needs_user_review: "Next: read this cleanup check's findings yourself before you move anything."
  },
  recoveryDelete: {
    yes: "Next: if you agree, tick the box and delete them yourself. The safety archives stay either way.",
    no: "Next: keep them in Recovery. Press Cancel; you can still restore them from Recovery.",
    needs_user_review: "Next: look at these files in Recovery yourself before you delete anything."
  },
  appListRemoval: {
    yes: "Next: if you agree, finish the removal yourself.",
    no: "Next: keep it in your AI apps. Untick Remove from AI apps, or press Cancel.",
    needs_user_review: "Next: check in your AI apps whether you still use this project before you remove it."
  }
};

function sourceCopy(source: string | undefined) {
  return SOURCE_COPY[(source ?? "jev") as Source] ?? SOURCE_COPY.jev;
}

/** Backend text with a Technical details part (Codex's own output, for example), or a Codex
 * failure: shown through the same presenter as Explain with AI, details behind a closed toggle. */
export function hasTechnicalDetails(text: string): boolean {
  return /\n\s*Technical details:\s/.test(text) || text.startsWith("Codex couldn't answer:");
}

/** "Jev: No, keep it and look closer": who answered, then the answer. */
export function secondOpinionHeadline(advice: Pick<Advice, "answeredBy" | "choice">): string {
  const who = advice.answeredBy || "The second opinion";
  const answer = ANSWER_TEXT[advice.choice];
  return answer ? `${who}: ${answer}` : `${who} answered`;
}

/** "Answered by Jev · jev-1.13.0": who answered and the version or model that answered, so a
 * newer Jev shows its own version. */
export function secondOpinionAnsweredBy(advice: Pick<Advice, "answeredBy" | "model">, fallbackName = "the second opinion"): string {
  const who = advice.answeredBy || fallbackName;
  const model = advice.model?.trim();
  return model ? `Answered by ${who} · ${model}` : `Answered by ${who}`;
}

function requestHost(url: string): string {
  try { return new URL(url).host || url; } catch { return url; }
}

/** Where the request goes, in words, from the destination the backend bound into the preview. */
export function secondOpinionDestination(disclosure: Pick<Disclosure, "destination" | "url">): string {
  switch (disclosure.destination) {
    case "typesafe": return `Goes to TypeSafe over the internet (${disclosure.url}).`;
    case "openrouter": return `Goes to OpenRouter over the internet (${disclosure.url}), which passes it to TypeSafe's Jev.`;
    case "this_pc": return `Goes to ${requestHost(disclosure.url)} on this PC (${disclosure.url}). Stays on this PC.`;
    case "codex": return `Goes to ${CODEX_OPTION.destination}.`;
    default: return `Goes to ${requestHost(disclosure.url)} over the internet (${disclosure.url}).`;
  }
}

/** The findings as they appear in any source's request: Jev's `state`, or the text after
 * "Findings (JSON):" in the prompt sent to your AI. */
function findingsState(body: Record<string, unknown>): string | null {
  if (typeof body.state === "string") return body.state;
  const messages = Array.isArray(body.messages) ? body.messages.map((message) => (message as { content?: unknown } | null)?.content) : [];
  for (const text of [...messages, body.input]) {
    if (typeof text !== "string") continue;
    const marker = text.indexOf("Findings (JSON):\n");
    if (marker >= 0) return text.slice(marker + "Findings (JSON):\n".length);
  }
  return null;
}

/** Plain counts of what the request carries, read from the exact body shown below it. */
export function describeJevRequest(requestBody: string, place: Place = "cleanupCheck"): string {
  const words = PLACE_COPY[place] ?? PLACE_COPY.cleanupCheck;
  try {
    const body = JSON.parse(requestBody) as Record<string, unknown>;
    const raw = findingsState(body);
    const state = raw ? JSON.parse(raw) as { facts?: unknown[]; limitations?: unknown[]; blockers?: unknown[] } : null;
    if (!state) throw new Error("unexpected request shape");
    const count = (items: unknown[] | undefined, one: string, many: string) => {
      const n = Array.isArray(items) ? items.length : 0;
      return `${n.toLocaleString()} ${n === 1 ? one : many}`;
    };
    return `${count(state.facts, "finding", "findings")} ${words.request}, ${count(state.limitations, "limit", "limits")} and ${count(state.blockers, "warning", "warnings")}. No full paths and no file contents.`;
  } catch {
    return words.fallback;
  }
}

const ASK_OFF_HELP: Record<AskEntry, string> = {
  jev: "Jev isn't set up. Open Settings › AI assistance › Second opinion. Under Who answers? choose Jev.",
  general: "General AI isn't set up. Open Settings › AI assistance › Set up Explain with AI."
};

/**
 * Second opinion for one place. `context` names the place (Delete, Move, Recovery's Delete
 * permanently or Remove from AI apps); without it, `planJobId` names a Review & clean cleanup
 * check. The host keys this component by its place, so a new place is a new ask.
 */
export function DecisionProviderReview({ planJobId, context, onCheckOutdated, onAnswer, caution }: {
  planJobId?: string | null;
  context?: DecisionContext | null;
  onCheckOutdated?: () => void;
  /** A caution about AI answers, shown under the ask only once Second opinion is set up. */
  caution?: string;
  /** The answer shown now, or null when none is (cleared, expired or a new ask). Only the host's
   *  own next step reads it; the backend records the answer itself and decides what it allows. */
  onAnswer?: (choice: Advice["choice"] | null) => void;
}) {
  const [place] = useState(() => secondOpinionPlace(planJobId, context));
  const where: Place = place && "context" in place ? place.context.kind : "cleanupCheck";
  const words = PLACE_COPY[where];
  const [preview, setPreview] = useState<Disclosure | null>(null);
  const [advice, setAdvice] = useState<Advice | null>(null);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [setup, setSetup] = useState<SetupState>("checking");
  const [entries, setEntries] = useState<{ jev: Source | null; general: boolean }>({ jev: null, general: false });
  const [ask, setAsk] = useState<AskEntry | null>(null);
  // While Second opinion is off: the first-time offer at a removal decision (secondOpinionOffer.ts).
  const [offerView, setOfferView] = useState<SecondOpinionOfferView>({ kind: "off-card" });
  // Inside Delete, Delete permanently or Remove…: that dialog's own close action (dialogCloseContext).
  const closeDialog = useContext(DialogCloseContext);
  // Where to set up an entry, shown when Settings can't be opened without leaving a dialog.
  const [setupLater, setSetupLater] = useState<string | null>(null);
  const savedConfig = useRef<{ source?: string; jev?: { runsAt?: string } | null } | null>(null);
  const generalReady = useRef(false);
  const source: Source = ask === "general" ? "explain_ai" : entries.jev ?? "jev";
  const generation = useRef(0);
  // A send is on its way while busy with a preview shown (preparing clears the preview).
  const sending = useRef(false);
  // The id of the send on its way. Stop names it, so a Stop pressed before the backend has
  // registered that send still stops it (it then sends nothing).
  const sendId = useRef("");
  useEffect(() => { sending.current = busy && preview !== null; }, [busy, preview]);
  useEffect(() => () => {
    generation.current += 1;
    // Its answer can't be shown any more: stop the send too, as Stop waiting does.
    if (sending.current && place) void invoke("decision_provider_cancel", { ...place, sendId: sendId.current }).catch(() => undefined);
  }, [place]);
  useEffect(() => {
    let live = true;
    void (async () => {
      try {
        let config = await invoke<{ source?: string; jev?: { runsAt?: string } | null }>("decision_provider_get");
        // General AI is the Explain with AI provider: when that is off it can't be asked.
        const ai = await invoke<{ mode: string }>("ai_provider_get").catch(() => null);
        if (!live) return;
        const generalOn = !(ai && ai.mode === "off");
        let found = secondOpinionEntries(config, generalOn);
        if (found.setup === "off") {
          const view = secondOpinionOfferView(where, readSecondOpinionOffer(), { jev: secondOpinionEntries({ source: "jev", jev: config?.jev }, true).setup === "on", general: generalOn });
          if (view.kind === "apply") {
            // The person chose this entry earlier and it is set up now: save it as the default.
            // Saving sends nothing; each ask still shows its request first.
            config = { source: view.entry, jev: config?.jev ?? null };
            await invoke("decision_provider_set", { config, key: null });
            if (!live) return;
            found = secondOpinionEntries(config, generalOn);
          } else {
            setOfferView(view);
          }
        }
        savedConfig.current = config;
        generalReady.current = generalOn;
        setEntries({ jev: found.jev, general: found.general });
        setAsk(found.initial);
        setSetup(found.setup);
      } catch {
        if (live) setSetup("unknown");
      }
    })();
    return () => { live = false; };
  }, [where]);
  const onAnswerRef = useRef(onAnswer);
  onAnswerRef.current = onAnswer;
  useEffect(() => { onAnswerRef.current?.(advice?.choice ?? null); }, [advice]);
  useEffect(() => { if (!advice) return; const timer = setTimeout(() => { setAdvice(null); setMessage("This answer is more than 5 minutes old, so it was cleared. Nothing changed. Press See exactly what will be sent to ask again."); }, 300_000); return () => clearTimeout(timer); }, [advice]);
  // A refusal that asks for a new cleanup check ("Press Check again, then ask
  // again.") calls onCheckOutdated, which unlinks this check's backup so the
  // Check again button isn't left disabled.
  async function prepare() {
    const id = ++generation.current; setBusy(true); setAdvice(null); setPreview(null);
    try { const value = await invoke<Disclosure>("decision_provider_preview", (ask ? { ...place, ask } : place) ?? {}); if (id === generation.current) { setPreview(value); setMessage(""); } }
    catch (error) { if (id === generation.current) { setMessage(String(error)); if (/\bPress Check again\b/.test(String(error))) onCheckOutdated?.(); } }
    finally { if (id === generation.current) setBusy(false); }
  }
  async function send() {
    if (!preview) return;
    const approved = preview; const id = ++generation.current; setBusy(true); setMessage("");
    sendId.current = `send-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
    try {
      // The backend rebuilds the request for the entry named in `approved`, for this place only.
      const result = await invoke<Advice>("decision_provider_send", { ...place, approved, sendId: sendId.current });
      if (id !== generation.current) return;
      if (result.evidenceFingerprint !== approved.evidenceFingerprint) throw new Error("The findings changed while waiting for the answer, so the answer was dropped. Press See exactly what will be sent to ask again.");
      setAdvice(result); setPreview(null);
    } catch (error) { if (id === generation.current) { setMessage(String(error)); setPreview(null); if (/\bPress Check again\b/.test(String(error))) onCheckOutdated?.(); } }
    finally { if (id === generation.current) setBusy(false); }
  }
  function dismiss() {
    const stopping = busy && preview !== null;
    const viaCodex = preview?.destination === "codex";
    generation.current += 1; setBusy(false); setPreview(null); setAdvice(null);
    // Stop the send, not only the wait: the backend checks this stop immediately before
    // anything is sent, and tells a Codex session to stop. Whether Codex stops before it passes
    // the findings on isn't known here, so the Codex message promises nothing about that.
    if (stopping && place) void (async () => { try { await invoke("decision_provider_cancel", { ...place, sendId: sendId.current }); } catch { /* The send is already over. */ } })();
    setMessage(!stopping
      ? "Preview cancelled. Nothing was sent."
      : viaCodex
        ? "Stopped. Code Hangar told Codex to stop. If Codex stops before passing the findings on, they stay on this PC. Anything already sent can't be taken back, and Code Hangar will ignore its answer."
        : "Stopped. If Code Hangar hadn't started sending the request yet, it won't be sent. If it had, it can't be taken back, and Code Hangar will ignore its answer.");
  }
  // Picking the other entry is a new ask: the preview and any answer from the first one go.
  function pickAsk(next: AskEntry) {
    if (busy || next === ask) return;
    generation.current += 1; setAsk(next); setPreview(null); setAdvice(null); setMessage("");
  }
  // The first-time offer's buttons. Each only saves the default Second opinion entry, or opens
  // its setup: it never sends anything and never touches the removal the person is deciding.
  async function answerOffer(choice: AskEntry | "not-now") {
    rememberSecondOpinionOffer(choice);
    if (choice === "not-now") { setOfferView({ kind: "quiet" }); return; }
    const config = savedConfig.current;
    const ready = choice === "jev" ? secondOpinionEntries({ source: "jev", jev: config?.jev }, true).setup === "on" : generalReady.current;
    if (!ready) {
      // Only shows where to set it up: opening Settings here would change the page behind an
      // open Delete dialog, out of reach. The Set up button on the next card does that on purpose.
      setOfferView({ kind: "finish-setup", entry: choice });
      return;
    }
    setBusy(true);
    try {
      const next = { source: choice, jev: config?.jev ?? null };
      await invoke("decision_provider_set", { config: next, key: null });
      savedConfig.current = next;
      const found = secondOpinionEntries(next, generalReady.current);
      setEntries({ jev: found.jev, general: found.general });
      setAsk(found.initial);
      setSetup(found.setup);
      setMessage(choice === "jev" ? "Second opinion will ask Jev. Nothing was sent." : "Second opinion will ask General AI. Nothing was sent.");
    } catch (error) { setMessage(String(error)); } finally { setBusy(false); }
  }
  // Every Set up button. Outside a dialog it opens Settings › AI assistance. Inside one it never
  // changes the page behind the dialog: it closes the dialog first (and says so on the button),
  // or, with no close action to hand, says where to go when the person is done.
  function setUp(section: AiSetupSection, event: MouseEvent<HTMLButtonElement>) {
    const inDialog = closeDialog !== null || event.currentTarget.closest('[aria-modal="true"]') !== null;
    setSetupLater(runSecondOpinionSetup(secondOpinionSetupRoute(inDialog, closeDialog !== null), section, {
      closeDialog,
      openSetup: () => requestAiSetup(section)
    }));
  }
  function setupButton(section: AiSetupSection, label: string, help: string) {
    return <button className="secondary-button" type="button" onClick={(event) => setUp(section, event)} data-help={closeDialog ? SECOND_OPINION_CLOSE_AND_SET_UP_HELP : help}>
      {closeDialog ? secondOpinionCloseAndSetUpLabel(label) : label}
    </button>;
  }
  const setupLaterLine = setupLater ? <p className="muted">{setupLater}</p> : null;
  // While a request is on its way, the running-tasks panel lists it with this same Stop waiting.
  const sendingTo = busy && preview ? sourceCopy(preview.source ?? source).name : null;
  // Two reviews of the same place can be mounted at once (a dialog over its
  // screen), so the id is this mounted review's own, never just the place.
  const reviewInstance = useId();
  useRunningTask(sendingTo && place ? {
    id: `second-opinion:${where}:${reviewInstance}`,
    label: `Waiting for a second opinion from ${sendingTo}`,
    stop: {
      label: "Stop waiting",
      help: `Stops the request to ${sendingTo}. If sending hasn't started, nothing is sent. Anything already sent can't be taken back, and its answer is ignored.`,
      run: dismiss
    }
  } : null);
  if (!place) return null;
  if (setup === "off" && offerView.kind === "offer") {
    return <div className="jev-off-card second-opinion-offer" role="group" aria-label="Second opinion">
      <p><strong>{SECOND_OPINION_OFFER_COPY.question}</strong> {SECOND_OPINION_OFFER_COPY.detail}</p>
      <button className="secondary-button" type="button" disabled={busy} onClick={() => void answerOffer("jev")} data-help={SECOND_OPINION_OFFER_COPY.useJevHelp}>{SECOND_OPINION_OFFER_COPY.useJev}</button>
      <button className="secondary-button" type="button" disabled={busy} onClick={() => void answerOffer("general")} data-help={SECOND_OPINION_OFFER_COPY.useGeneralHelp}>{SECOND_OPINION_OFFER_COPY.useGeneral}</button>
      <button className="secondary-button" type="button" disabled={busy} onClick={() => void answerOffer("not-now")} data-help={SECOND_OPINION_OFFER_COPY.notNowHelp}>{SECOND_OPINION_OFFER_COPY.notNow}</button>
      {message ? <p role="status">{message}</p> : null}
    </div>;
  }
  if (setup === "off" && offerView.kind === "quiet") {
    return <p className="muted" role="status">{SECOND_OPINION_OFFER_COPY.notNowLine}</p>;
  }
  if (setup === "off" && offerView.kind === "finish-setup") {
    const entry = offerView.entry;
    return <div className="jev-off-card" role="status">
      <p>{closeDialog ? secondOpinionSetUpLater(entry) : secondOpinionFinishSetup(entry)}</p>
      {setupButton(entry === "jev" ? "jev" : "provider", entry === "jev" ? "Set up Jev" : "Set up General AI", entry === "jev" ? "Opens Second opinion with the Jev connection ready to set up. Nothing is sent." : "Opens Set up Explain with AI for General AI. Nothing is sent.")}
      {setupLaterLine}
    </div>;
  }
  if (setup === "off") {
    return <div className="jev-off-card" role="status">
      <p><strong>Second opinion is off.</strong> A <Term help={CONNECTOR_TERM_HELP.secondOpinion}>second opinion</Term> gives advice before you remove files, from Jev or General AI. Nothing is sent until you set it up.</p>
      {setupButton("second-opinion", "Set up Second opinion", "Opens Settings › AI assistance › Second opinion so you can choose who answers. Nothing is sent.")}
      {setupLaterLine}
    </div>;
  }
  if (setup === "ai-off") {
    return <div className="jev-off-card" role="status">
      <p><strong>General AI isn&apos;t set up yet.</strong> Second opinion uses General AI, the AI you set up for Explain with AI, so there&apos;s nothing to ask yet. Nothing was sent.</p>
      {setupButton("provider", "Set up General AI", "Opens Set up Explain with AI for General AI. Nothing is sent.")}
      {setupLaterLine}
    </div>;
  }
  const copy = sourceCopy(preview?.source ?? source);
  const next = advice ? ANSWER_NEXT_STEP[where][advice.choice] : undefined;
  const askPanel = <details className="settings-disclosure">
    <summary data-help={`Ask ${copy.name} what it thinks of ${words.about}. You see the exact request first.`}>Ask for a second opinion</summary>
    {setup === "on" ? <fieldset className="removed-notes-choice second-opinion-ask">
      <legend>Ask</legend>
      {(["jev", "general"] as const).map((entry) => {
        const ready = entry === "jev" ? entries.jev !== null : entries.general;
        return <label key={entry} className="toggle-row" data-help={ready ? (entry === "jev" ? "Asks Jev this time. Your saved choice in Settings doesn't change." : "Asks General AI, the AI you set up for Explain with AI, this time. Your saved choice in Settings doesn't change.") : ASK_OFF_HELP[entry]}>
          <input type="radio" name={`second-opinion-ask-${where}`} value={entry} checked={ask === entry} disabled={busy || !ready} onChange={() => pickAsk(entry)} />
          <span>{entry === "jev" ? "Jev" : "General AI"}{ready ? null : <small>{ASK_OFF_HELP[entry]}</small>}</span>
        </label>;
      })}
    </fieldset> : null}
    <p>{copy.about} It reads {words.reads} and answers Yes, No or &ldquo;Check this yourself&rdquo;. It never moves or deletes files or completes the final confirmation.{where === "reviewDeleteLinks" ? <> For a <Term help={CONNECTOR_TERM_HELP.linkHold}>link hold</Term>, an AI answer is advice only and cannot pass the hold. You review the warning, make that local choice yourself and still confirm the action.</> : null}</p>
    <button className="secondary-button" type="button" disabled={busy || setup === "checking"} onClick={() => void prepare()} data-help={setup !== "checking" ? `Prepares the request on this PC so you can read it. Nothing is sent to ${copy.name} yet.` : "Code Hangar is still reading your Second opinion settings. Nothing is sent."}>See exactly what will be sent</button>
    {preview ? <div>
      <p><strong>What will be sent:</strong> {describeJevRequest(preview.requestBody, where)}{preview.destination === "codex" ? " The path to the Codex app shown below is used on this PC to start it and isn't part of the text sent." : null}</p>
      <p>{secondOpinionDestination(preview)} If {copy.name} can&apos;t answer, no other AI is asked.</p>
      {/* Open, not collapsed: the person sees exactly what leaves the PC before any send. Codex
          exchanges its own technical messages too, so for Codex this is the text sent, said so. */}
      {preview.destination === "codex" ? <p className="ai-send-disclosure-raw-title">The text that will be sent</p> : <p className="ai-send-disclosure-raw-title">The exact request</p>}
      <pre className="source-preview" style={{ width: "100%", minWidth: 0, boxSizing: "border-box", whiteSpace: "pre-wrap", overflowWrap: "anywhere", maxHeight: "20rem", overflow: "auto" }}>{preview.requestBody}</pre>
      {preview.destination === "codex" ? <p className="muted">{CODEX_OPTION.transport}</p> : null}
      <button className="secondary-button" type="button" disabled={busy} onClick={() => void send()} data-help={preview.destination === "codex" ? `Sends the text shown above to ${copy.name} through Codex. The answer is advice only.` : `Sends exactly the request shown above to ${copy.name}. The answer is advice only.`}>{copy.send}</button>
      <button className="secondary-button" type="button" onClick={dismiss} data-help={busy ? `Stops the request to ${copy.name}. If sending hasn't started, nothing is sent. Anything already sent can't be taken back, and its answer is ignored.` : "Closes this preview. Nothing is sent."}>{busy ? "Stop waiting" : "Cancel"}</button>
    </div> : null}
    {busy ? <p role="status">{preview ? copy.waiting : "Preparing the request on this PC. Nothing is sent yet."}</p> : null}
    {advice ? <div role="status">
      <h4>{secondOpinionHeadline(advice)}</h4>
      <p>{next ?? "Next: read the findings yourself before you decide anything."}</p>
      {advice.reason ? <p>Reason given: {advice.reason}</p> : null}
      <p>It never moves or deletes files or completes the final confirmation.{where === "reviewDeleteLinks" ? " For a link hold, this answer is advice only and cannot pass the hold. You review the warning, make that local choice yourself and still confirm the action." : null} This answer is cleared after 5 minutes.</p>
      <ul>{[...advice.blockers, ...advice.limitations].map((text, i) => <li key={i}>{text}</li>)}</ul>
      <small className="muted">{secondOpinionAnsweredBy(advice, copy.name)}</small>
    </div> : null}
    {message ? (hasTechnicalDetails(message)
      ? <div role="status"><BackendMessageDetails message={message} /></div>
      : <p role="status">{message}</p>) : null}
  </details>;
  if (!caution || setup === "checking") return askPanel;
  return <>{askPanel}<p className="plan-value-note">{caution}</p></>;
}
