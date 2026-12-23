// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

import { LEARNING_TUTORIALS, LearningCenter, filterLearningTutorials, learningStepText, learningTutorial, visibleLearningTutorials, type LearningTutorialId } from "../views/LearningCenter";
import { CONNECTOR_LEARNING_TUTORIALS } from "../views/ConnectorLearningCenter";

// Steps are found by their stable id, never by a title that copy edits may change.
const stepById = (id: LearningTutorialId, stepId: string) => {
  const found = learningTutorial(id, false)?.steps.find((step) => step.id === stepId);
  if (!found) throw new Error(`Tutorial ${id} has no step ${stepId}`);
  return found;
};

describe("learning center coverage", () => {
  it("covers every major workflow without exposing Connector-only guides in Local", () => {
    const local = visibleLearningTutorials(false);
    const connector = visibleLearningTutorials(true, CONNECTOR_LEARNING_TUTORIALS);
    const localIds = new Set(local.map((tutorial) => tutorial.id));

    expect(localIds).toEqual(new Set([
      "first-steps",
      "find-projects",
      "project-workspace",
      "what-changed",
      "files-and-editing",
      "sessions-and-connections",
      "discover",
      "review-and-clean",
      "recovery",
      "protected-locations",
      "appearance-and-windows",
      "shortcuts", "drafts-and-values", "project-removal", "scan-maintenance", "viewer-and-navigation", "checks-and-comments"
    ]));
    expect(local.every((tutorial) => !tutorial.connectorOnly)).toBe(true);
    expect(connector).toHaveLength(LEARNING_TUTORIALS.length + CONNECTOR_LEARNING_TUTORIALS.length);
    expect(connector.map((tutorial) => tutorial.id)).toContain("ai-explain");
    expect(connector.map((tutorial) => tutorial.id)).toContain("connected-ai-apps");
    expect(connector.map((tutorial) => tutorial.id)).toContain("learn-code");
    expect(connector.map((tutorial) => tutorial.id)).toContain("ai-cleanup");
    expect(visibleLearningTutorials(false, CONNECTOR_LEARNING_TUTORIALS)).toEqual(local);
  });

  it("gives every tutorial a useful route and a multi-step walkthrough", () => {
    for (const tutorial of [...LEARNING_TUTORIALS, ...CONNECTOR_LEARNING_TUTORIALS]) {
      expect(tutorial.summary.length).toBeGreaterThan(20);
      expect(tutorial.destinationLabel.length).toBeGreaterThan(5);
      expect(tutorial.steps.length).toBeGreaterThanOrEqual(4);
      expect(tutorial.steps.every((step) => step.title.length > 5 && step.body.length > 40)).toBe(true);
      expect(tutorial.steps.every((step) => step.detail === undefined || step.detail.length > 20)).toBe(true);
    }
  });

  it("keeps each Local step short, with the finer points behind More detail", () => {
    for (const tutorial of LEARNING_TUTORIALS) {
      for (const step of tutorial.steps) {
        const sentences = step.body.split(/(?<=[.?!])\s+/).filter(Boolean);
        expect(sentences.length, `${tutorial.id}/${step.id}`).toBeLessThanOrEqual(3);
        expect(step.body.length, `${tutorial.id}/${step.id}`).toBeLessThanOrEqual(180);
      }
    }
  });

  it("separates restoring files from returning a project to the catalogue", () => {
    const restore = learningStepText(stepById("recovery", "restore-moved-file"));
    // Restore re-lists a project whose files go back to its original folder
    // (App.tsx reports reregisteredPath); somewhere else it does not.
    expect(restore).toContain("Restoring a project's files to their original folder adds the project back to your list");
    expect(restore).toContain("restoring them to another folder doesn't");
    expect(restore).toContain("add it again with Add projects");
    expect(restore).toContain("Restoring an AI app's project list is separate");
    // The old guide claimed the opposite of what Recovery does.
    expect(restore).not.toContain("does not add a removed project to the list");
    const recoveryView = readFileSync(new URL("../views/RecoveryView.tsx", import.meta.url), "utf8") as string;
    expect(recoveryView).toContain("Restoring to the original folder adds the project back to your list.");
  });

  it("explains Connected AI apps concepts across separate supported-host and manual-tool guides", () => {
    const tutorials = ["connected-ai-apps", "manual-ai-tools"].map((id) => learningTutorial(id as LearningTutorialId, true, CONNECTOR_LEARNING_TUTORIALS)!);
    const text = tutorials.flatMap((tutorial) => tutorial.steps.map((step) => `${step.title} ${step.body}`)).join(" ");

    for (const concept of ["projects", "permissions", "only once", "ten minutes", "Pause all AI changes", "Requests waiting for your approval", "activity", "Remove access"]) {
      expect(text.toLocaleLowerCase()).toContain(concept.toLocaleLowerCase());
    }
    expect(learningTutorial("connected-ai-apps", false)).toBeNull();
    expect(learningTutorial("manual-ai-tools", false)).toBeNull();
  });

  it("finds operations explained inside steps rather than only matching card titles", () => {
    expect(filterLearningTutorials(LEARNING_TUTORIALS, "tick the box to turn on editing").map((tutorial) => tutorial.id)).toContain("files-and-editing");
    expect(filterLearningTutorials(CONNECTOR_LEARNING_TUTORIALS, "three questions in a row").map((tutorial) => tutorial.id)).toContain("learn-code");
    expect(filterLearningTutorials(LEARNING_TUTORIALS, "does-not-exist")).toEqual([]);
    // Words that only appear behind More detail are still found.
    expect(filterLearningTutorials(LEARNING_TUTORIALS, "Backup options").map((tutorial) => tutorial.id)).toContain("review-and-clean");
    expect(stepById("review-and-clean", "back-up-first").body).not.toContain("Backup options");
  });

  it("ignores duplicate or unknown stored completion IDs when reporting progress", () => {
    const html = renderToStaticMarkup(createElement(LearningCenter, {
      connectorBuild: false,
      completedIds: ["first-steps", "first-steps", "ai-explain", "removed-guide" as LearningTutorialId],
      onStart: () => undefined,
      onReplayFirstRun: () => undefined
    }));
    expect(html).toContain(`1 of ${LEARNING_TUTORIALS.length} completed`);
  });

  it("explains reader positions, source line numbers and the actual readability settings", () => {
    const position = stepById("files-and-editing", "tabs-and-place");
    const reading = stepById("files-and-editing", "read-comfortably");
    expect(position.body).toContain("separate scroll positions");
    expect(position.body).toContain("not after restart");
    expect(reading.body).toContain("not part of copied text");
    expect(reading.body).toContain("Page Up and Page Down");
    expect(reading.destination).toEqual({ kind: "settings", view: "appearance" });
  });

  it("opens the actual route for cross-workspace steps", () => {
    const stepRoute = (id: LearningTutorialId, stepId: string) => stepById(id, stepId).destination ?? learningTutorial(id, false)!.destination;
    expect(stepRoute("project-workspace", "disk-space")).toEqual({ kind: "project", view: "space" });
    expect(stepRoute("sessions-and-connections", "file-links-how-sure")).toEqual({ kind: "project", view: "connections" });
    expect(stepRoute("what-changed", "then-review-clean")).toEqual({ kind: "review" });
    const discover = learningTutorial("discover", false)!;
    expect(discover.steps.map((step) => step.destination ?? discover.destination)).toEqual(
      ["projects", "search", "lost", "assets", "duplicates", "organize"].map((view) => ({ kind: "discover", view }))
    );
    expect(learningTutorial("scan-maintenance", false)?.destination).toEqual({ kind: "settings", view: "folders" });
    expect(stepRoute("appearance-and-windows", "open-from-explorer")).toEqual({ kind: "settings", view: "advanced" });
  });
});
