import { hasTauriRuntime } from "./api";

export type ConnectorAcceptanceScenario = "fixture" | "status-error" | "action-error";

/** An explicit development-browser rehearsal, never a native capability. */
export function browserConnectorAcceptanceScenario(search?: string): ConnectorAcceptanceScenario | null {
  if (!import.meta.env.DEV || !["connector", "test"].includes(import.meta.env.MODE)
    || hasTauriRuntime() || typeof window === "undefined") return null;
  const value = new URLSearchParams(search ?? window.location.search).get("acceptanceConnector");
  return value === "fixture" || value === "status-error" || value === "action-error" ? value : null;
}

/** Keep shipped demo projects out of real grants; expose them only to the fake browser API. */
export function connectorSettingsProjects<T extends { source: string }>(projects: T[]): T[] {
  if (import.meta.env.DEV && browserConnectorAcceptanceScenario()) return projects;
  return projects.filter((project) => project.source !== "fixture");
}
