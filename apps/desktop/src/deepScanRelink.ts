import type { ProjectSummary, SessionDiscoveryCandidate } from "./types";

function normalizedLocalPath(value: string) {
  return value.replace(/[\\/]+$/, "").replace(/\//g, "\\").toLocaleLowerCase();
}

/**
 * Discovery runs before strong candidates are registered, so those sessions are
 * initially labelled as unregistered project references. Registration already
 * refreshes the lightweight project list; reuse that exact result to attach the
 * new project ids instead of repeating the expensive filesystem/app discovery.
 */
export function relinkDiscoveredSessions(
  sessions: readonly SessionDiscoveryCandidate[],
  projects: readonly ProjectSummary[]
): SessionDiscoveryCandidate[] {
  const projectIdByPath = new Map(projects.map((project) => [normalizedLocalPath(project.path), project.id]));
  return sessions.map((session) => {
    const ids = new Set(session.linkedRegisteredProjectIds);
    for (const path of session.linkedProjectPaths) {
      const projectId = projectIdByPath.get(normalizedLocalPath(path));
      if (projectId != null) ids.add(projectId);
    }
    const linkedRegisteredProjectIds = [...ids];
    if (linkedRegisteredProjectIds.length === 0) return session;
    return {
      ...session,
      linkedRegisteredProjectIds,
      association: "registered_project"
    };
  });
}
