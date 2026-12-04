// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { connectorGuidedTourStepCopy } from "../views/ConnectorGuidedTour";
import { CONNECTOR_LEARNING_TUTORIALS, LearningCenter as ConnectorLearningCenter } from "../views/ConnectorLearningCenter";
import { guidedTourStepCopy, TOUR_REPLAY_PLACE, tourReplayHint, tourSkipHelp, type GuidedTourMode } from "../views/GuidedTour";
import { GuidedTour } from "../views/GuidedTourSpotlight";
import { LEARNING_REPLAY_NOTE, LEARNING_SKIP_HELP, LearningCenter, LearningWizardDialog, visibleLearningTutorials } from "../views/LearningCenter";

// Owner request (13 Oct 2026): every tour, tutorial and guided step can be
// skipped at any step with a visible Skip, skipping says where to find it again,
// and all of them come back from one place: Settings › Help & tutorials.

const noop = () => undefined;
const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const PLACE = "Settings › Help & tutorials";
/** How React writes text into markup. */
const html = (text: string) => text.replace(/&/g, "&amp;").replace(/'/g, "&#x27;");

const tours = [
  ["Local", guidedTourStepCopy],
  ["AI Connector", connectorGuidedTourStepCopy]
] as const;

describe("welcome tours: Skip at every step, and where to replay them", () => {
  it("names one place to replay from", () => {
    expect(TOUR_REPLAY_PLACE).toBe(PLACE);
  });

  for (const [edition, stepCopy] of tours) {
    for (const mode of ["first-run", "replay"] as GuidedTourMode[]) {
      for (const hasRealProjects of [false, true]) {
        it(`${edition} ${mode}${hasRealProjects ? " with projects" : ""}: every step shows Skip and the replay place`, () => {
          const steps = [...stepCopy(mode, hasRealProjects)];
          expect(steps.length).toBeGreaterThan(3);
          // Render the tour starting at each step in turn: the card a person sees on that step.
          steps.forEach((_, index) => {
            const markup = renderToStaticMarkup(createElement(GuidedTour, {
              steps: steps.slice(index), mode, productName: "Code Hangar", onFinish: noop, onSkip: noop
            }));
            const skip = markup.match(/<button type="button" class="tour-skip"[^>]*>([^<]*)<\/button>/);
            const step = steps[index];
            if (index === steps.length - 1 && step.secondaryActionLabel) {
              // The last card's Finish closes the tour exactly as Skip would: only one is shown.
              expect(skip, `step ${index + 1}`).toBeNull();
              expect(markup).toContain(`>${step.secondaryActionLabel}</button>`);
            } else {
              expect(skip?.[1], `step ${index + 1}`).toBe(mode === "replay" ? "Close tour" : "Skip tour");
              expect(skip?.[0]).toContain(html(PLACE));
            }
            const lastWithFinish = index === steps.length - 1 && Boolean(steps[index].secondaryActionLabel);
            expect(markup).toContain(`<p class="tour-replay-hint">${html(tourReplayHint(mode, lastWithFinish))}</p>`);
            // Where Skip is hidden, the hint doesn't promise it (22v review).
            if (lastWithFinish) expect(markup).not.toContain("skip the tour at any step");
          });
          expect(tourSkipHelp(mode, steps)).toContain(PLACE);
          expect(tourReplayHint(mode)).toContain(PLACE);
        });
      }
    }
  }

  it("says where to replay the tour after it is skipped or closed", () => {
    const app = read("../App.tsx");
    const skip = app.slice(app.indexOf("const skipTour = useCallback"), app.indexOf("const tourSteps: TourStep[]"));
    const statuses = [...skip.matchAll(/"(Tour closed\.[^"]*)"/g)].map((match) => match[1]);
    expect(statuses.length).toBe(3);
    for (const status of statuses) expect(status).toContain(PLACE);
  });

  it("replays each edition's own tour from Help & tutorials", () => {
    const app = read("../App.tsx");
    // The Help & tutorials page and the Appearance page both start the same replay.
    expect(app).toContain("onReplayFirstRun={startTour}");
    expect(app).toContain("replayTour={startTour}");
    expect(app).toMatch(/const startTour = useCallback\([\s\S]*?setTourMode\("replay"\);/);
    // A replay in the AI Connector edition shows the Connector tour, AI step included.
    expect(app).toMatch(/\{tourActive && mutationCapabilityCheck !== "checking" \? connectorFrontendBuild \? \([\s\S]*?<ConnectorGuidedTour[\s\S]*?mode=\{tourMode \?\? "first-run"\}/);
    expect(connectorGuidedTourStepCopy("replay", true).some((step) => step.title === "Choose how AI helps")).toBe(true);
  });
});

describe("step-by-step guides: Skip at every step, and one place to find them again", () => {
  const editions = [
    ["Local", false, visibleLearningTutorials(false)],
    ["AI Connector", true, visibleLearningTutorials(true, CONNECTOR_LEARNING_TUTORIALS)]
  ] as const;

  for (const [edition, connectorBuild, tutorials] of editions) {
    it(`${edition}: every guide shows Skip guide, and its help names where to find it again`, () => {
      expect(LEARNING_SKIP_HELP).toContain(PLACE);
      for (const tutorial of tutorials) {
        const markup = renderToStaticMarkup(createElement(LearningWizardDialog, {
          tutorialId: tutorial.id, connectorBuild, extraTutorials: connectorBuild ? CONNECTOR_LEARNING_TUTORIALS : [],
          onClose: noop, onComplete: noop, onOpenDestination: noop
        }));
        const skip = markup.match(/<button type="button" class="secondary-button learning-skip"[^>]*>([^<]*)<\/button>/);
        expect(skip?.[1], tutorial.id).toBe("Skip guide");
        expect(skip?.[0], tutorial.id).toContain(`data-help="${html(LEARNING_SKIP_HELP)}"`);
        expect(markup, tutorial.id).toMatch(/aria-label="Close tutorial" data-help="[^"]*Settings › Help &amp; tutorials/);
      }
      // Skip doesn't depend on the step: it sits outside the step-specific branches.
      const wizard = read("../views/LearningCenter.tsx");
      expect(wizard.match(/className="secondary-button learning-skip" onClick=\{onClose\}/g)?.length).toBe(1);
    });

    it(`${edition}: Help & tutorials lists every guide and the welcome tour, and says so`, () => {
      const Center = connectorBuild ? ConnectorLearningCenter : LearningCenter;
      const markup = renderToStaticMarkup(createElement(Center, { connectorBuild, completedIds: [], onStart: noop, onReplayFirstRun: noop }));
      expect(markup).toContain("Replay welcome tour");
      expect(markup).toContain(html(LEARNING_REPLAY_NOTE));
      for (const tutorial of tutorials) {
        expect(markup, tutorial.id).toContain(`Start tutorial: ${html(tutorial.title)}`);
      }
    });
  }

  it("says where to find a guide again after it is closed or skipped", () => {
    const app = read("../App.tsx");
    expect(app).toContain("onClose={closeLearningTutorial}");
    const close = app.slice(app.indexOf("const closeLearningTutorial = useCallback"), app.indexOf("const completeLearningTutorial = useCallback"));
    expect(close).toContain(`Open it again any time from ${PLACE}.`);
  });
});
