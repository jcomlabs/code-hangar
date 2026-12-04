import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import {
  CONNECTOR_SETTINGS_TOUR_SELECTOR,
  connectorGuidedTourStepCopy,
  connectorGuidedTourSteps
} from "../views/ConnectorGuidedTour";
import { guidedTourArrowAction, tourCardPosition } from "../views/GuidedTourSpotlight";
import {
  guidedTourStepCopy,
  guidedTourStorageKey,
  replayExampleVisibility,
  tourSkipHelp,
  TOUR_FINISH_LABELS,
  TOUR_SELECTORS,
  TOUR_STEP_COPY,
  type TourStep
} from "../views/GuidedTour";
import { SECTION_LABELS } from "../workspaceRoute";
import { shouldShowDemoProjects, visibleProjects } from "../projectVisibility";
import type { ProjectSummary } from "../types";

describe("native compact tour placement", () => {
  it("uses measured text height rather than assuming a 200px card", () => {
    const position = tourCardPosition({ top: 102, left: 10, width: 255, height: 177 }, 1072, 502, 224);
    expect(position.top).toBe(102);
    expect(position.left).toBe(277);
    expect(position.top + 224).toBeLessThanOrEqual(490);
  });
  it.each([[320, 240], [640, 360], [1072, 502], [1280, 720]])("keeps variable-height cards inside %sx%s", (width, height) => {
    for (const cardHeight of [170, 225, 340, 700]) {
      for (const top of [-100, 0, 150, height - 30, height + 100]) {
        const position = tourCardPosition({ top, left: width - 30, width: 80, height: 40 }, width, height, cardHeight);
        expect(position.top).toBeGreaterThanOrEqual(12);
        expect(position.left).toBeGreaterThanOrEqual(12);
        expect(position.left + position.width).toBeLessThanOrEqual(width - 12);
        expect(position.top + Math.min(cardHeight, height - 24)).toBeLessThanOrEqual(height - 12);
      }
    }
  });
});

const stepBySelector = (steps: readonly TourStep[], selector: string) =>
  steps.find((step) => step.selector === selector);

function expectAnchorsUsedOnce(steps: readonly TourStep[]) {
  const known = new Set<string>(Object.values(TOUR_SELECTORS));
  for (const step of steps) {
    if (step.selector) expect(known).toContain(step.selector);
  }
  for (const selector of Object.values(TOUR_SELECTORS)) {
    expect(steps.filter((step) => step.selector === selector)).toHaveLength(1);
  }
}

describe("edition-specific guided tours", () => {
  it("keeps the Local tour short and anchored to the real workflow", () => {
    expect(TOUR_STEP_COPY).toHaveLength(8);
    expect(TOUR_STEP_COPY[0].selector).toBeUndefined();
    // A first run ends by pointing at Add projects, the control the last step names. A replay
    // returns to where it started, so it stays centered.
    expect(TOUR_STEP_COPY.at(-1)?.selector).toBe(TOUR_SELECTORS.addProjects);
    expect(guidedTourStepCopy("replay", true).at(-1)?.selector).toBeUndefined();
    expect(TOUR_STEP_COPY.filter((step) => step.selector)).toHaveLength(7);
    expectAnchorsUsedOnce(TOUR_STEP_COPY);

    const workspace = stepBySelector(TOUR_STEP_COPY, TOUR_SELECTORS.workspace);
    for (const label of ["What changed", "Project docs", "Files", "AI conversations", "Values", "previous version"]) {
      expect(workspace?.body).toContain(label);
    }
    const safeManage = stepBySelector(TOUR_STEP_COPY, TOUR_SELECTORS.safeManage)?.body;
    expect(safeManage).toContain("Checking changes nothing");
    // Owner-approved help line (Q8, the interface wording contract decision 13): deleting happens in
    // Review & clean too, and moving to a recovery folder stays the way to decide later.
    expect(safeManage).toContain("Delete files in Review & clean to free up space. If you're not sure yet, move them to a recovery folder instead, then restore them or delete them later in Recovery.");
    expect(safeManage).not.toContain("back up first, then move files to a recovery folder");
  });

  it("names the approved places line in both tours (Q8)", () => {
    // Owner tour review, 24 Nov 2026.
    const approved = "Review & clean: check what takes space and what removing it would affect. Recovery: get back files you moved or backed up, and see everything Code Hangar has done.";
    for (const steps of [TOUR_STEP_COPY, connectorGuidedTourStepCopy("first-run", true)]) {
      expect(stepBySelector(steps, TOUR_SELECTORS.nav)?.body).toContain(approved);
    }
    expect(stepBySelector(TOUR_STEP_COPY, TOUR_SELECTORS.safeManage)?.body).toContain("Delete files in Review & clean to free up space. If you're not sure yet, move them to a recovery folder instead, then restore them or delete them later in Recovery.");
    expect(stepBySelector(connectorGuidedTourStepCopy("first-run", true), TOUR_SELECTORS.safeManage)?.body).toContain("Files are deleted or moved only when you confirm, and moved files can be put back from Recovery.");
  });

  it("opens with the promise and names the four places exactly as the navigation does", () => {
    expect(TOUR_STEP_COPY[0].body).toContain("Your files never change unless you confirm");
    const places = stepBySelector(TOUR_STEP_COPY, TOUR_SELECTORS.nav);
    expect(places?.title).toBe("Four places to know");
    const navigation = readFileSync(new URL("../PrimaryNavigation.tsx", import.meta.url), "utf8") as string;
    // The tour and the top navigation read the same names from SECTION_LABELS.
    expect(Object.values(SECTION_LABELS)).toEqual(["Projects", "Review & clean", "Recovery", "Settings"]);
    for (const id of ["projects", "review", "recovery", "settings"] as const) {
      expect(places?.body).toContain(`${SECTION_LABELS[id]}:`);
      expect(navigation).toContain(`label: SECTION_LABELS.${id}`);
    }
  });

  it.each([false, null])("describes the actual cleanup check in both editions when file actions are %s", (fileActions) => {
    for (const copy of [guidedTourStepCopy, connectorGuidedTourStepCopy]) {
      for (const mode of ["first-run", "replay"] as const) {
        const steps = copy(mode, true, fileActions);
        const places = stepBySelector(steps, TOUR_SELECTORS.nav);
        expect(places?.body).toContain("see what was backed up, moved or deleted");
        const inspection = stepBySelector(steps, TOUR_SELECTORS.safeManage);
        expect(inspection?.body).toContain(fileActions === false ? "This version only checks" : "until Code Hangar confirms");
        expect(steps.map((step) => step.body).join(" ")).not.toMatch(/then delete it|Delete files in Review & clean|restore them or delete them later|Editing stays off until you turn it on/);
      }
    }
  });

  it("contains no Connector capability advertising in the Local tutorial", () => {
    for (const [mode, hasRealProjects] of [["first-run", true], ["first-run", false], ["replay", true]] as const) {
      const text = guidedTourStepCopy(mode, hasRealProjects).map((step) => `${step.title} ${step.body} ${step.actionLabel ?? ""}`).join(" ");
      for (const connectorOnly of [
        "AI Connector", "local model server", "your own API", "provider", "exact destination", "Local interpretation", "model adds signals",
        // Current Connector names (the interface wording contract), so the guard keeps checking after the rewrite.
        "Explain with AI", "connected AI apps", "Jev", "AI assistance", "AI server on this PC", "local AI model", "online AI service", "ChatGPT", "(sends now)"
      ]) {
        expect(text, `${mode}/${hasRealProjects}`).not.toContain(connectorOnly);
      }
    }
  });

  it("adds one clear model step only to Code Hangar AI Connector", () => {
    const connector = connectorGuidedTourStepCopy("first-run", true);
    expect(connector).toHaveLength(9);
    expectAnchorsUsedOnce(connector.filter((step) => step.selector !== CONNECTOR_SETTINGS_TOUR_SELECTOR));
    expect(connector.filter((step) => step.selector === CONNECTOR_SETTINGS_TOUR_SELECTOR)).toHaveLength(1);
    const text = connector.map((step) => `${step.title} ${step.body}`).join(" ");
    expect(text).toContain("Code Hangar AI Connector");
    // The owner-approved "Choose how AI helps" step (tour review, 24 Sep; the navigation contract):
    // services appear only as examples, a local one and an online one side by side, and nothing is locked in.
    const settingsStep = connector.find((step) => step.selector === CONNECTOR_SETTINGS_TOUR_SELECTOR)!;
    // Shortened in the owner tour review (24 Nov 2026): what the section is for, and that it is off.
    expect(settingsStep.body).toBe("In Settings › AI assistance: AI that explains your code, and a second opinion before you remove files. Both stay off until you set them up.");
    // The first step says what this version contains and that it is off by default, never that
    // some other version has it on (owner review, 4 Oct 2026).
    const welcome = connector[0].body;
    expect(welcome).toContain("This version includes AI help, off until you set it up");
    expect(welcome).not.toContain("stays off until you set it up, and every file change");
    expect(welcome).toContain("Code Hangar finds the projects you worked on with your AI tools and lets you see and manage them.");
    // Plain sentences, no dash asides (owner, 12 Oct 2026: the em dash had crept back in).
    expect(welcome).not.toMatch(/[—–]/);
    // Owner tour review (24 Nov 2026): the tour names no AI service.
    for (const service of ["OpenAI", "Codex", "ChatGPT"]) {
      expect(text).not.toContain(service);
    }
    // Owner tour review (24 Nov 2026): the person confirms every file change, and AI only advises.
    expect(text).toContain("Files are deleted or moved only when you confirm");
    expect(text).toContain("AI answers are only advice: they never move or delete anything.");
    // Retired names must not come back (the interface wording contract banned words). "General AI" is
    // allowed again as the name of the AI entry Explain with AI uses .
    for (const retired of ["Jev Choice", "decision engine", "two independent entries"]) {
      expect(text).not.toContain(retired);
    }
  });

  it("opens and spotlights the real AI Connector settings control", () => {
    const selectExample = vi.fn();
    const openConnectorSettings = vi.fn();
    const openLearningCenter = vi.fn();
    const steps = connectorGuidedTourSteps("first-run", true, selectExample, openConnectorSettings, openLearningCenter);
    const connectorSettings = stepBySelector(steps, CONNECTOR_SETTINGS_TOUR_SELECTOR);
    const workspace = stepBySelector(steps, TOUR_SELECTORS.workspace);
    const safeManage = stepBySelector(steps, TOUR_SELECTORS.safeManage);
    const learning = stepBySelector(steps, TOUR_SELECTORS.learning);

    expect(connectorSettings?.before).toBe(openConnectorSettings);
    expect(workspace?.before).toBe(selectExample);
    expect(safeManage?.before).toBe(selectExample);
    expect(learning?.before).toBe(openLearningCenter);
    connectorSettings?.before?.();
    expect(openConnectorSettings).toHaveBeenCalledOnce();
    expect(selectExample).not.toHaveBeenCalled();
  });

  it("spotlights controls that are really on screen, not a hidden copy of them", () => {
    // `data-journey` is rendered by the sidebar and by the closed brand flyout, and the flyout
    // comes first in the document, so an unscoped selector measured a hidden 0×0 button and the
    // step showed with no spotlight at all (owner review, 4 Oct 2026).
    expect(TOUR_SELECTORS.safeManage).toBe('nav.primary-nav [data-journey="review"]');
    expect(TOUR_SELECTORS.learning).toBe('nav.primary-nav [data-journey="settings"]');
    // The workspace step talks about the project's tabs, so it spotlights the tab strip rather
    // than the whole pane: the card is then placed under the tabs instead of over them.
    expect(TOUR_SELECTORS.workspace).toBe('[data-tour="tour-workspace-tabs"]');
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain('data-tour="tour-add-projects"');
    const center = readFileSync(new URL("../views/ProjectCenterView.tsx", import.meta.url), "utf8") as string;
    expect(center).toContain('className="project-workspace-nav" aria-label="Project workspace" data-tour="tour-workspace-tabs"');
    const nav = readFileSync(new URL("../PrimaryNavigation.tsx", import.meta.url), "utf8") as string;
    // Both copies of the nav still carry the attribute the scoped selector walks from.
    expect(nav).toContain("data-journey={id}");
  });

  it("offers the example projects before handing over to Add projects", () => {
    for (const copy of [guidedTourStepCopy, connectorGuidedTourStepCopy]) {
      const emptyOutro = copy("first-run", false).at(-1)!;
      // First-use review (27 Nov 2026): the last step offers Add projects… or Finish,
      // and neither one hides the example projects.
      expect(emptyOutro.body).toBe("Add projects… lets you choose Find all my projects, which adds the projects your AI apps worked on. Nothing is sent anywhere. Finish keeps the example projects, so you can look around first.");
      // And the step points at that control.
      expect(emptyOutro.selector).toBe(TOUR_SELECTORS.addProjects);
      const projectsStep = stepBySelector(copy("first-run", false), TOUR_SELECTORS.projects);
      expect(projectsStep?.body).toContain("you can open one now and look around");
      expect(projectsStep?.body).toContain("these examples are hidden");
    }
  });

  it("tracks completion separately for each edition and tutorial revision", () => {
    // Bumped from v4 on purpose with the plain-words rewrite: returning people see the new tour once.
    expect(guidedTourStorageKey("local")).toBe("codehangar:tutorial-done-v5:local");
    expect(guidedTourStorageKey("connector")).toBe("codehangar:tutorial-done-v5:connector");
    expect(guidedTourStorageKey("local")).not.toBe(guidedTourStorageKey("connector"));
  });
});

describe("guided tour endings", () => {
  it("describes main workflow guides without claiming unverified total feature coverage", () => {
    expect(stepBySelector(TOUR_STEP_COPY, TOUR_SELECTORS.learning)?.title).toBe("Step-by-step guides for the main tasks");
    expect(TOUR_STEP_COPY.map((step) => step.title).join(" ")).not.toContain("Every feature has a tutorial");
    for (const steps of [TOUR_STEP_COPY, connectorGuidedTourStepCopy("first-run", true)]) {
      expect(steps.map((step) => `${step.title} ${step.body}`).join(" ")).not.toMatch(/every (feature|task)/i);
    }
  });
  it("hands an empty first run to Add projects without doing that to existing catalogs", () => {
    for (const copy of [guidedTourStepCopy, connectorGuidedTourStepCopy]) {
      const emptyOutro = copy("first-run", false).at(-1);
      expect(emptyOutro?.body).toContain("Add projects…");
      expect(emptyOutro?.body).not.toContain("opens next");
      expect(emptyOutro?.body).toContain("Find all my projects");
      expect(emptyOutro?.body).toContain("Nothing is sent anywhere");
      expect(emptyOutro?.actionLabel).toBe("Add projects…");
      expect(emptyOutro?.actionHelp).toContain("open Add projects");
      expect(emptyOutro?.actionHelp).toContain("the example projects stay");
      expect(emptyOutro?.secondaryActionLabel).toBe("Finish");
      expect(emptyOutro?.secondaryActionHelp).toContain("The example projects stay until you add your own.");

      const existingOutro = copy("first-run", true).at(-1);
      expect(existingOutro?.body).toContain("Review & clean");
      expect(existingOutro?.body).not.toContain("Find all my projects");
      expect(existingOutro?.actionLabel).toBe("Open Overview");
      expect(existingOutro?.actionHelp).toContain("Projects › Overview");
    }
  });

  it("only closes the tour on Skip; no way out of the tour hides the examples (first-use review, 27 Nov)", () => {
    // Native QA B7: skipping must not remove the example projects or open Add projects.
    for (const copy of [guidedTourStepCopy, connectorGuidedTourStepCopy]) {
      const empty = copy("first-run", false);
      const existing = copy("first-run", true);
      expect(empty.at(-1)?.actionLabel).toBe(TOUR_FINISH_LABELS.addProjects);
      const emptySkip = tourSkipHelp("first-run", empty);
      expect(emptySkip).toContain("Close the tour and go to Projects › Overview");
      expect(emptySkip).toContain("the example projects stay until you add your own");
      expect(emptySkip).not.toContain("Add projects");
      expect(emptySkip).not.toContain("hidden");
      const existingSkip = tourSkipHelp("first-run", existing);
      expect(existingSkip).toContain("Close the tour and go to Projects › Overview");
      expect(existingSkip).not.toContain("example projects");
    }
    const replay = guidedTourStepCopy("replay", true);
    expect(tourSkipHelp("replay", replay)).toBe(replay.at(-1)?.actionHelp);
    // App.tsx: both editions pass the same finishTour / skipTour to their tour.
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    const finishStart = app.indexOf("const finishTour = useCallback");
    const skipStart = app.indexOf("const skipTour = useCallback");
    const skipEnd = app.indexOf("const tourSteps: TourStep[]");
    expect(finishStart).toBeGreaterThanOrEqual(0);
    expect(skipStart).toBeGreaterThan(finishStart);
    expect(skipEnd).toBeGreaterThan(skipStart);
    const finish = app.slice(finishStart, skipStart);
    const skip = app.slice(skipStart, skipEnd);
    for (const body of [finish, skip]) {
      expect(body).toContain("showOverview();");
      expect(body).toContain("closeReplayTour(");
    }
    // Add projects… on the last step opens Add projects; Finish only closes. Neither
    // hides the example projects or saves a choice the person didn't make.
    expect(finish).not.toContain("setShowDemoProjects(");
    expect(finish).toContain('if (choice === "primary") setAddProjectsVisible(true);');
    expect(finish).toContain("Example projects stay until you add yours.");
    // Skip leaves the examples and Add projects exactly as they were.
    expect(skip).not.toContain("setShowDemoProjects(");
    expect(skip).not.toContain("setAddProjectsVisible(");
    expect(app.split("onSkip={skipTour}").length - 1).toBe(2);
    expect(app.split("onFinish={finishTour}").length - 1).toBe(2);
  });

  it("keeps replay copy side-effect free", () => {
    const replay = guidedTourStepCopy("replay", true);
    expect(replay).toHaveLength(8);
    expect(replay[0].body).toBe("This short tour uses the project you have open. Your files don't change, and when the tour closes, your project, screen and panel layout will be restored.");
    expect(replay[2].body).toBe("This list stays as you set it up. Filtering or pinning changes only this list, never your folders. Detailed view adds sorting and more filters.");
    expect(replay.at(-1)?.title).toBe("That's the tour");
    expect(replay.at(-1)?.body).toContain("return to the screen where you started");
    expect(replay.at(-1)?.body).not.toContain("Find all my projects");
    expect(replay.at(-1)?.actionLabel).toBe("Back to where I was");
    expect(replay.map((step) => step.body).join(" ")).not.toContain("xample project");
  });

  it("says a replay with only example projects uses an example project (tour review, 24 Sep)", () => {
    const local = guidedTourStepCopy("replay", false);
    expect(local[0].body).toBe("This short tour uses an example project. Your files don't change, and when the tour closes, your screen and panel layout will be restored.");
    expect(local[2].body).toBe("Example projects are listed here until you add your own. Filtering or pinning changes only this list, never your folders.");
    const connector = connectorGuidedTourStepCopy("replay", false);
    expect(connector[0].body).toBe("This short tour covers this version, AI included, using an example project. Your files don't change, and when the tour closes, your screen and panel layout will be restored.");
    expect(connector[2].body).toBe(local[2].body);
    expect(connectorGuidedTourStepCopy("replay", true)[0].body).toBe("This short tour covers this version, AI included. Your files don't change, and when the tour closes, your project, screen and panel layout will be restored.");
    // Neither example-only replay promises to restore a project it never opened.
    expect(local[0].body).not.toContain("your project,");
    expect(connector[0].body).not.toContain("your project,");
  });

  it("lists hidden example projects during a replay without projects of your own, then restores the saved choice (#12)", () => {
    const examples = [{ id: 1, source: "fixture" }, { id: 2, source: "fixture" }] as ProjectSummary[];
    // Examples the person hid with Hide example projects (a saved choice).
    const saved = false;
    expect(visibleProjects(examples, saved)).toEqual([]);
    const plan = replayExampleVisibility(0, shouldShowDemoProjects(examples, saved), saved);
    // During the replay: step 3's "Example projects are listed here" is true, and the
    // example step 4 opens (projects[0], App.tsx selectTourExample) is in the list.
    expect(plan.during).toBeNull();
    expect(visibleProjects(examples, plan.during)).toEqual(examples);
    expect(visibleProjects(examples, plan.during)).toContain(examples[0]);
    for (const copy of [guidedTourStepCopy, connectorGuidedTourStepCopy]) {
      const steps = copy("replay", false);
      expect(steps[0].body).toMatch(/(uses|using) an example project/);
      expect(steps[2].body).toBe("Example projects are listed here until you add your own. Filtering or pinning changes only this list, never your folders.");
    }
    // After Close tour or the last button: the saved choice is back and the list is empty again.
    expect(plan.restore).toBe(false);
    expect(visibleProjects(examples, plan.restore ?? null)).toEqual([]);

    // A replay that already lists the examples, or that has projects of your own, changes nothing.
    const withReal = [...examples, { id: 3, source: "scan" }] as ProjectSummary[];
    for (const [count, shown, preference] of [[0, true, null], [0, true, true], [1, false, false], [1, true, true], [1, false, null]] as const) {
      expect(replayExampleVisibility(count, shown, preference)).toEqual({ during: preference, restore: undefined });
    }
    expect(replayExampleVisibility(1, shouldShowDemoProjects(withReal, false), false).restore).toBeUndefined();

    // App.tsx wiring: startTour keeps the saved choice in the replay origin and shows the
    // examples; closeReplayTour (Close tour and the last button) puts the choice back, and
    // so does a file opened from Windows that replaces the replay.
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    const start = app.slice(app.indexOf("const startTour = useCallback"), app.indexOf("const returnReplayFocus = useCallback"));
    expect(start).toContain("const examples = replayExampleVisibility(realProjectCount, demosVisible, showDemoProjects);");
    expect(start).toContain("demoPreference: examples.restore");
    expect(start).toContain("if (examples.restore !== undefined) setShowDemoProjects(examples.during);");
    const close = app.slice(app.indexOf("const closeReplayTour = useCallback"), app.indexOf("const finishTour = useCallback"));
    expect(close).toContain("if (origin.demoPreference !== undefined) setShowDemoProjects(origin.demoPreference);");
    const finish = app.slice(app.indexOf("const finishTour = useCallback"), app.indexOf("const skipTour = useCallback"));
    const skip = app.slice(app.indexOf("const skipTour = useCallback"), app.indexOf("const tourSteps: TourStep[]"));
    for (const body of [finish, skip]) {
      // indexOf returns -1 for a missing call, which is "less than" anything, so pin presence first.
      const closeAt = body.indexOf("closeReplayTour(");
      expect(closeAt).toBeGreaterThanOrEqual(0);
      expect(closeAt).toBeLessThan(body.indexOf("return;"));
    }
    const shellOpen = app.slice(app.indexOf("const previewShellOpenPath = useCallback"), app.indexOf("setBackgroundStatus(`Opening ${displayLocalPath(path)} from Windows.`);"));
    expect(shellOpen).toContain("if (replayOrigin?.demoPreference !== undefined) setShowDemoProjects(replayOrigin.demoPreference);");
    const clearAt = shellOpen.indexOf("tourReplayOriginRef.current = null;");
    expect(clearAt).toBeGreaterThanOrEqual(0);
    expect(clearAt).toBeLessThan(shellOpen.indexOf("setShowDemoProjects(replayOrigin.demoPreference);"));
    expect(clearAt).toBeLessThan(shellOpen.indexOf("setTourMode(null);"));
    // closeReplayTour also clears the origin before putting the saved choice back, so the
    // persistence effect below saves the restored value.
    const closeClearAt = close.indexOf("tourReplayOriginRef.current = null;");
    expect(closeClearAt).toBeGreaterThanOrEqual(0);
    expect(closeClearAt).toBeLessThan(close.indexOf("setShowDemoProjects(origin.demoPreference);"));
    // startTour records the origin before the temporary change it must not save.
    const originAt = start.indexOf("tourReplayOriginRef.current = {");
    expect(originAt).toBeGreaterThanOrEqual(0);
    expect(originAt).toBeLessThan(start.indexOf("setShowDemoProjects(examples.during);"));
  });

  it("never saves a replay's temporary example setting, so a quit mid-replay keeps the saved choice (#12 follow-up)", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    const removeAt = app.indexOf("window.localStorage.removeItem(SHOW_DEMO_PROJECTS_STORAGE_KEY);");
    expect(removeAt).toBeGreaterThanOrEqual(0);
    // The persistence effect is the only writer of the saved choice.
    expect(app.split("window.localStorage.removeItem(SHOW_DEMO_PROJECTS_STORAGE_KEY)").length - 1).toBe(1);
    expect(app.split("window.localStorage.setItem(SHOW_DEMO_PROJECTS_STORAGE_KEY").length - 1).toBe(1);
    const effectStart = app.lastIndexOf("useEffect(() => {", removeAt);
    const effectEnd = app.indexOf("}, [showDemoProjects]);", removeAt);
    expect(effectStart).toBeGreaterThanOrEqual(0);
    expect(effectEnd).toBeGreaterThan(removeAt);
    const effect = app.slice(effectStart, effectEnd);
    const guard = "if (tourReplayOriginRef.current?.demoPreference !== undefined) return;";
    const guardAt = effect.indexOf(guard);
    expect(guardAt).toBeGreaterThanOrEqual(0);
    // The guard runs before both the remove (automatic) and the save (shown / hidden).
    expect(guardAt).toBeLessThan(effect.indexOf("window.localStorage.removeItem(SHOW_DEMO_PROJECTS_STORAGE_KEY);"));
    expect(guardAt).toBeLessThan(effect.indexOf("window.localStorage.setItem(SHOW_DEMO_PROJECTS_STORAGE_KEY"));
  });

  it.each(["PANE_COLLAPSE_STORAGE_KEY", "LAST_WORKSPACE_ROUTE_STORAGE_KEY"])(
    "keeps the saved %s during replay and resumes saving afterwards", (storageKey) => {
      const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
      const write = app.indexOf(`window.localStorage.setItem(${storageKey},`);
      const start = app.lastIndexOf("useEffect(() => {", write);
      const end = app.indexOf("}, [", write);
      expect(write).toBeGreaterThan(start);
      const persist = new Function("window", storageKey, "startupRouteResolved", "tourReplayOriginRef",
        "paneCollapsed", "currentWorkspaceRoute", app.slice(start + "useEffect(() => {".length, end));
      const storage = new Map<string, string>();
      const browser = { localStorage: { setItem: (key: string, value: string) => storage.set(key, value) } };
      const save = (replaying: boolean, left: boolean, primaryView: string) => persist(browser, storageKey, true,
        { current: replaying ? {} : null }, { left }, () => ({ primaryView }));
      save(false, true, "settings");
      const original = storage.get(storageKey);
      expect(original).toBeDefined();
      save(true, false, "project");
      expect(storage.get(storageKey)).toBe(original);
      save(false, false, "overview");
      expect(storage.get(storageKey)).not.toBe(original);
    }
  );

  it("explains Show this step the same way in both editions' guides step", () => {
    for (const steps of [guidedTourStepCopy("first-run", true), connectorGuidedTourStepCopy("first-run", true)]) {
      const guides = steps.find((step) => step.selector === TOUR_SELECTORS.learning)!;
      expect(guides.body).toContain("In a guide, Show this step takes you to the screen that step is about.");
      expect(guides.body).not.toContain("Show this step opens the screen a step talks about");
      expect(guides.body).toContain("The Guide button at the top opens the guide for the screen you're on.");
    }
    // "Find anything fast" is unchanged by the tour review.
    expect(guidedTourStepCopy("first-run", true).some((step) => step.title === "Find anything fast")).toBe(true);
  });
});

describe("guided tour keyboard", () => {
  const key = { key: "ArrowRight", defaultPrevented: false, altKey: false, ctrlKey: false, metaKey: false, shiftKey: false };
  it("leaves Enter and Space to the focused Back, Skip or Next button", () => {
    for (const button of ["Back", "Skip", "Next"]) {
      expect(guidedTourArrowAction({ ...key, key: "Enter" }, false), button).toBeNull();
      expect(guidedTourArrowAction({ ...key, key: " " }, false), button).toBeNull();
    }
    expect(guidedTourArrowAction({ ...key, key: "Escape" }, false)).toBeNull();
  });

  it("uses unmodified arrows only inside the tour, never fields or already-handled keys", () => {
    expect(guidedTourArrowAction(key, false)).toBe("next");
    expect(guidedTourArrowAction({ ...key, key: "ArrowLeft" }, false)).toBe("back");
    expect(guidedTourArrowAction(key, true)).toBeNull();
    for (const modifier of ["altKey", "ctrlKey", "metaKey", "shiftKey", "defaultPrevented"]) {
      expect(guidedTourArrowAction({ ...key, [modifier]: true }, false)).toBeNull();
    }
  });

  it("wires the modal trap and local key handler without any app-wide keyboard listener", () => {
    const source = readFileSync(new URL("../views/GuidedTourSpotlight.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain("useDialogFocusTrap(onSkip, returnFocus)");
    expect(source).toContain("onKeyDown={onTourKeyDown}");
    expect(source).toContain("data-dialog-initial-focus");
    expect(source).not.toContain('addEventListener("keydown"');
    expect(source).toContain("onClick={goBack}");
    expect(source).toContain("onClick={onSkip}");
    expect(source).toContain("onDialogKeyDown(event)");
    expect(source).not.toContain('event.key === "Enter"');
  });
});

describe("the tour waits for what this version can do", () => {
  // 24 Nov review: the tour started before the file-action check answered, so its
  // Recovery steps said "until Code Hangar confirms" and then changed mid-tour.
  it("renders only once the capability check has answered", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
    expect(app).toContain('{tourActive && mutationCapabilityCheck !== "checking" ? connectorFrontendBuild ? (');
  });
});