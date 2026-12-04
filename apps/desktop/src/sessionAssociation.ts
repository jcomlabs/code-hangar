import { displayAppText, sessionAppMeta } from "./app-meta";
import type { SessionDiscoveryCandidate } from "./types";

/** What one session preview read asks for. */
export type SessionPreviewLoadKind = "initial" | "more" | "full" | "reveal";

export function sessionAssociationLabelText(association: string) {
  if (association === "registered_project") return "In a project you added";
  if (association === "unregistered_project_reference") return "Mentions a folder you haven't added";
  if (association === "loose_session") return "Without a project";
  return "AI conversation";
}

export function sessionAssociationHelpText(session: SessionDiscoveryCandidate) {
  if (session.association === "registered_project") {
    return "It worked in a folder that belongs to a project you added.";
  }
  if (session.association === "unregistered_project_reference") {
    return "It mentions a folder you haven't added. Add that folder to see it as a project.";
  }
  if (session.association === "loose_session") {
    return "No project folder could be linked to it.";
  }
  // Name the app, not its store ("Saved by Claude", never "Saved by Claude Code sessions").
  const app = sessionAppMeta(session);
  return app.slug === "other" ? "Saved by an AI app on this PC." : `Saved by ${app.label} on this PC.`;
}

// "Codex session" and "Codex" both read as "Codex conversation".
export function conversationKindText(session: SessionDiscoveryCandidate) {
  return `${displayAppText(session.sessionKind).replace(/\s*session$/i, "")} conversation`;
}
