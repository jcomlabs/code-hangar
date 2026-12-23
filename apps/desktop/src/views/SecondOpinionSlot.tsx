import { lazy, Suspense } from "react";

import type { DecisionContext } from "./DecisionProviderReview";

export type { DecisionContext } from "./DecisionProviderReview";

// Only the AI Connector has a second opinion; the Local edition never loads it.
const ProviderReview = import.meta.env.MODE === "connector" || import.meta.env.MODE === "test"
  ? lazy(() => import("./DecisionProviderReview").then((module) => ({ default: module.DecisionProviderReview }))) : null;

/** A stable key for a place: a new place, delete mode, check or project is a new ask. */
export function secondOpinionKey(context: DecisionContext): string {
  switch (context.kind) {
    case "cleanupCheck": return `cleanupCheck:${context.planJobId}`;
    // The ticked folders the scan keeps as one item are part of the list asked about, so a
    // change of ticks is a new ask.
    case "reviewDelete": return `reviewDelete:${context.planJobId}:${context.mode}${context.unlisted ? `:${context.unlisted.rebuildable ? "r" : ""}${context.unlisted.git ? "g" : ""}${context.unlisted.caches ? "c" : ""}${context.unlisted.private ? "p" : ""}${context.unlisted.protected ? "P" : ""}` : ""}`;
    case "reviewDeleteLinks": return `reviewDeleteLinks:${context.planJobId}:${context.mode}`;
    case "reviewMove": return `reviewMove:${context.planJobId}`;
    case "recoveryDelete": return `recoveryDelete:${context.previewId}:${context.digest}:${context.groupId}`;
    case "appListRemoval": return `appListRemoval:${context.projectId}:${context.fromHangar ? "list" : "apps"}`;
  }
}

/** Shown when Recovery's Delete permanently covers more than one project at once. */
export const SECOND_OPINION_ONE_PROJECT = "Second opinion looks at one project at a time. To ask about one, delete it on its own.";

/**
 * The Second opinion row for Delete, Move, Recovery's Delete permanently and Remove from AI
 * apps. It only advises: the host's mode, tick and buttons never read anything from it.
 * `context` null means there is no single place to ask about.
 */
export default function SecondOpinionSlot({ context, onAnswer }: { context: DecisionContext | null; onAnswer?: (choice: "yes" | "no" | "needs_user_review" | null) => void }) {
  if (!ProviderReview) return null;
  if (!context) return <p className="muted second-opinion-slot">{SECOND_OPINION_ONE_PROJECT}</p>;
  return <section className="second-opinion-slot" aria-label="Second opinion (optional)">
    <Suspense fallback={null}><ProviderReview key={secondOpinionKey(context)} context={context} onAnswer={onAnswer} /></Suspense>
    <p className="plan-value-note">AI can be wrong, and it only sees what Code Hangar found. Check the facts yourself before you continue.</p>
  </section>;
}
