import { useState } from "react";

import type { DeleteLinkHold } from "../types";
import SecondOpinionSlot, { type DecisionContext } from "./SecondOpinionSlot";

// Review & clean › Delete when a link points back to the folder being cleaned, or to a folder
// that holds it. AI Connector only: App loads this lazily in the
// Connector build, so the Local edition has none of its code or text. Every file stays by
// default. The person may ask a second opinion about this exact list, but its answer is advice
// only. Independently, the person can review the warning, tick "I understand" and ask the local
// backend to open a default-No Windows question for the exact list and links. Only native Yes
// records that local decision; the person still confirms the delete itself in a separate native
// question. No model answer authorizes either decision.

type Choice = "yes" | "no" | "needs_user_review";

/**
 * The copy for a hold made by `links` links: "the link" for exactly one, "the links" otherwise.
 * Whole sentences, never assembled, so each reads as written (and the Connector bundle check in
 * scripts/check-frontend-edition.mjs finds them as they are).
 */
export function linkHoldSecondOpinionCopy(links: number) {
  const one = links === 1;
  return {
    pointer: one
      ? "Not sure what to do? You can ask for a second opinion about this link. Its answer is advice only and cannot pass the link hold."
      : "Not sure what to do? You can ask for a second opinion about these links. Its answer is advice only and cannot pass the link hold.",
    yes: one
      ? "The second opinion says Yes. That answer is advice only: it cannot pass the link hold or authorize deletion."
      : "The second opinion says Yes. That answer is advice only: it cannot pass the link hold or authorize deletion.",
    notYes: "The second opinion didn't answer Yes. Its answer is advice only and cannot pass the link hold or authorize deletion.",
    localDecision: one
      ? "Review the warning and decide yourself. If you continue, Windows asks you to approve these exact link and list facts. After Yes, every file in this list can be deleted except the link. The link stays and isn't followed, and what it points to outside this list isn't touched."
      : "Review the warning and decide yourself. If you continue, Windows asks you to approve these exact link and list facts. After Yes, every file in this list can be deleted except the links. The links stay and aren't followed, and what they point to outside this list isn't touched.",
    understand: one
      ? "I understand every file in this list will be deleted, except the link"
      : "I understand every file in this list will be deleted, except the links",
    understandHelp: "Required before Code Hangar asks you in a Windows question (No is selected by default) about this exact link hold. You still confirm the final delete separately.",
    checkAgain: one ? "Check the files, keeping only the link" : "Check the files, keeping only the links",
    checkAgainHelp: one
      ? "Asks you in a Windows question (No is selected by default). Only Yes checks this list again so every file except the link can be deleted. Nothing is deleted until you confirm the delete separately."
      : "Asks you in a Windows question (No is selected by default). Only Yes checks this list again so every file except the links can be deleted. Nothing is deleted until you confirm the delete separately.",
    group: one ? "Delete past the link" : "Delete past the links",
    unreadable: "Code Hangar couldn't read every link in this list, so it can't offer deleting past them. Every file stays."
  };
}

export const LINK_HOLD_SECOND_OPINION_COPY = linkHoldSecondOpinionCopy(1);

export default function LinkHoldSecondOpinion({
  context,
  linkHold,
  deletePastLink,
  linksKept = 0
}: {
  context: Extract<DecisionContext, { kind: "reviewDeleteLinks" }>;
  linkHold: DeleteLinkHold;
  deletePastLink: () => void;
  /** Every link that stays, including ones that don't hold the list (they stay too). */
  linksKept?: number;
}) {
  const [answer, setAnswer] = useState<Choice | null>(null);
  const [understood, setUnderstood] = useState(false);
  const copy = linkHoldSecondOpinionCopy(Math.max(linkHold.linksTotal, linksKept));
  if (!linkHold.passable) return <p className="muted">{copy.unreadable}</p>;
  const onAnswer = (choice: Choice | null) => {
    setAnswer(choice);
  };
  return <div className="delete-files-link-hold-ask">
    <p>{copy.pointer}</p>
    <SecondOpinionSlot context={context} onAnswer={onAnswer} />
    {answer === "yes" ? <p role="status">{copy.yes}</p> : answer ? <p role="status">{copy.notYes}</p> : null}
    <div className="delete-files-danger" role="group" aria-label={copy.group}>
      <p>{copy.localDecision}</p>
      <label className="confirm-action-acknowledge" data-help={copy.understandHelp}>
        <input type="checkbox" checked={understood} onChange={(event) => setUnderstood(event.target.checked)} />
        <span>{copy.understand}</span>
      </label>
      <button type="button" className="secondary-button" disabled={!understood} data-help={copy.checkAgainHelp} onClick={() => { if (understood) deletePastLink(); }}>
        {copy.checkAgain}
      </button>
    </div>
  </div>;
}
