import { createContext } from "react";
import type { ReviewProjectGroup } from "./views/OverviewView";
import type { MapFilter } from "./views/ProjectHomeViews";
import type { ProjectView } from "./workspaceRoute";

/**
 * What the project tabs need to lead to the next step: open another tab of the
 * same project, start the whole-project cleanup check, and the list of projects
 * with new AI work (so What changed can offer the next one). App provides it
 * around the project workspace, so the reader does not have to pass these
 * through every tab. Every field is optional: a tab that does not get one simply
 * leaves out the matching button. In Viewer, App leaves out everything that leads
 * to Review & clean or to other projects, as the file menus do.
 */
export interface ProjectFlowActions {
  openProjectView?: (view: ProjectView) => void;
  startProjectCleanupCheck?: () => void;
  reviewProjectGroups?: ReviewProjectGroup[];
  /**
   * True only while the conversation list is complete and current (not restoring,
   * partial, cached, refreshing or failed). What changed says "all caught up" only
   * then: from an incomplete list, finding no next project proves nothing.
   */
  reviewListComplete?: boolean;
  openProjectRecap?: (projectId: number) => void;
}

export const ProjectFlowContext = createContext<ProjectFlowActions>({});

/*
 * Hand-offs between tabs. The tab that opens next reads the request when it
 * mounts. A request stays readable for a short time instead of being consumed on
 * first read, because React runs mount effects twice in development and a
 * project that is still loading mounts its tabs a moment later.
 */
const HANDOFF_MS = 15_000;

let fileLinksFilterRequest: { filter: MapFilter; until: number } | null = null;

export function requestFileLinksFilter(filter: MapFilter, now = Date.now()) {
  fileLinksFilterRequest = { filter, until: now + HANDOFF_MS };
}

export function pendingFileLinksFilter(now = Date.now()): MapFilter | null {
  if (!fileLinksFilterRequest || now > fileLinksFilterRequest.until) return null;
  return fileLinksFilterRequest.filter;
}

/** How What changed names one conversation: "<source kind>:<path>" (shown there as "session:<key>"). */
export function recapConversationKey(session: { sourceKind: string; path: string }) {
  return `${session.sourceKind}:${session.path}`;
}

let recapConversationRequest: { projectId: number; conversationKey: string; until: number } | null = null;

/** Ask What changed of `projectId` to open with this conversation selected. */
export function requestRecapConversation(projectId: number, conversationKey: string, now = Date.now()) {
  recapConversationRequest = { projectId, conversationKey, until: now + HANDOFF_MS };
}

export function pendingRecapConversation(projectId: number, now = Date.now()): string | null {
  const request = recapConversationRequest;
  if (!request || request.projectId !== projectId || now > request.until) return null;
  return request.conversationKey;
}

/** Called once the requested conversation is on screen, so later visits open as usual. */
export function clearRecapConversationRequest() {
  recapConversationRequest = null;
}

export function clearFileLinksFilterRequest() {
  fileLinksFilterRequest = null;
}
