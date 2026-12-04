import type { DiscoverView, PrimaryView } from "./workspaceRoute";

export type WorkspaceSection = "projects" | "review" | "recovery" | "settings";

// Legacy routes remain readable: saved discovery destinations now belong to their
// equivalent journey section rather than reopening a separate Discover workspace.
export function workspaceSection(primary: PrimaryView, discover: DiscoverView): WorkspaceSection {
  if (primary === "settings" || primary === "recovery") return primary;
  if (primary === "review") return "review";
  if (primary === "discover" && ["assets", "duplicates", "organize"].includes(discover)) return "review";
  return "projects";
}

export const PROJECT_DESTINATIONS: readonly DiscoverView[] = ["projects", "search", "lost"];
export const REVIEW_DESTINATIONS: readonly DiscoverView[] = ["organize", "assets", "duplicates"];
