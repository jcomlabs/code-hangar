import { describe, expect, it } from "vitest";
import { workspaceSection } from "../workspaceJourney";
import { parseWorkspaceRoute } from "../workspaceRoute";

describe("saved workspace journey", () => {
  it("retains old destinations while assigning a single primary section", () => {
    for (const [discoverView, section] of [["projects", "projects"], ["search", "projects"], ["lost", "projects"], ["assets", "review"], ["duplicates", "review"], ["organize", "review"]] as const) {
      const restored = parseWorkspaceRoute({ primaryView: "discover", discoverView, projectView: "files", settingsView: "appearance", rightPaneView: "inspector", selectedProjectId: 7 });
      expect(restored?.selectedProjectId).toBe(7);
      expect(restored && workspaceSection(restored.primaryView, restored.discoverView)).toBe(section);
    }
    expect(workspaceSection("project", "duplicates")).toBe("projects");
    expect(workspaceSection("overview", "duplicates")).toBe("projects");
    expect(workspaceSection("review", "projects")).toBe("review");
  });
});
