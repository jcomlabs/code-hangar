import type { DemoProjectPreference } from "../projectVisibility";
import { SECTION_LABELS } from "../workspaceRoute";

// The tour's steps and copy. The spotlight that shows them is in
// GuidedTourSpotlight.tsx, loaded only when a tour starts.

export type GuidedTourMode = "first-run" | "replay";
export type GuidedTourEdition = "local" | "connector";

export interface TourStep {
  /** CSS selector of the element to spotlight. Omit for a centered step (intro/outro). */
  selector?: string;
  title: string;
  body: string;
  /** Optional label for the final action. It names where the button takes you. */
  actionLabel?: string;
  /** Hover help for the final action: what happens when the tour closes. */
  actionHelp?: string;
  /** Optional second button on the last step, shown before the final action. */
  secondaryActionLabel?: string;
  /** Hover help for that second button. */
  secondaryActionHelp?: string;
  /** Side-effect to run before the step shows — e.g. select a demo project so its
   *  workspace is on screen for the next highlight. */
  before?: () => void;
}

/** The spotlight anchors the tour walks, in order. These must stay in sync with the
 *  real UI: each value is the selector queried by {@link GuidedTour}. Centered
 *  intro/outro steps have no anchor and are omitted here. */
export const TOUR_SELECTORS = {
  nav: ".primary-nav",
  projects: "[data-tour=\"tour-projects\"]",
  workspace: "[data-tour=\"tour-workspace-tabs\"]",
  // The sidebar's own item, not the hidden menu's copy of it: `data-journey` is rendered by both
  // the sidebar and the closed brand flyout, and the flyout comes first in the document, so an
  // unscoped selector would measure a hidden 0×0 button and leave the step with no spotlight.
  safeManage: "nav.primary-nav [data-journey=\"review\"]",
  quickOpen: "[data-tour=\"tour-quick-open\"]",
  // Settings, for the same reason: the step talks about "Settings › Help & tutorials", and the
  // person looks for Settings on the left.
  learning: "nav.primary-nav [data-journey=\"settings\"]",
  addProjects: "[data-tour=\"tour-add-projects\"]"
} as const;

// Tour copy follows the interface wording contract. Every label a step names ("Review &
// clean", "Quick open", "Show this step", "Add projects"…) must match the real
// control character for character. The four place names come from SECTION_LABELS,
// the same table the top navigation uses, and guided-tour.test.ts pins the rest.
// Keep bodies to about three short sentences: a tour card is 360px wide.

/** What the final button does, named after where it takes you. */
export const TOUR_FINISH_LABELS = {
  addProjects: "Add projects…",
  finish: "Finish",
  overview: "Open Overview",
  replay: "Back to where I was"
} as const;

/** Which last-step button closed the tour: the final action or the second one. */
export type TourFinishChoice = "primary" | "secondary";

const TOUR_FINISH_HELP = {
  addProjects: "Close the tour and open Add projects, where you choose how to find your projects. Nothing is added until you start, and the example projects stay.",
  finish: "Close the tour and go to Projects › Overview. The example projects stay until you add your own.",
  overview: "Close the tour and go to Projects › Overview. Nothing changes on your PC.",
  replay: "Close the tour and go back to the screen you started from. Nothing changes. You can replay it any time from Settings › Help & tutorials."
} as const;

/** Where every tour and guide can be found again. The tour card, Skip's help and
 *  the status line after a skip all name it (owner request, 13 Oct 2026). */
export const TOUR_REPLAY_PLACE = "Settings › Help & tutorials";

/** The small line on every tour card: the tour can be left at any step, and
 *  where to replay it. */
/**
 * The hint under each tour card. On the last first-run card that offers Finish, Skip
 * isn't shown, so the hint says how to see the tour again instead of "skip at any step".
 */
export function tourReplayHint(mode: GuidedTourMode, lastCardWithFinish = false) {
  if (lastCardWithFinish) return `You can replay the tour any time from ${TOUR_REPLAY_PLACE}.`;
  return mode === "replay"
    ? `You can close the tour at any step and replay it from ${TOUR_REPLAY_PLACE}.`
    : `You can skip the tour at any step and replay it from ${TOUR_REPLAY_PLACE}.`;
}

/** The four top-level places, in the order the navigation shows them. What
 *  Settings holds differs per edition, so each tour passes its own list. */
export function tourPlacesStep(settingsWhat: string, fileActions: boolean | null = true): TourStep {
  const reviewAndRecovery = fileActions
    ? `${SECTION_LABELS.review}: check what takes space and what removing it would affect. ${SECTION_LABELS.recovery}: get back files you moved or backed up, and see everything Code Hangar has done.`
    : `${SECTION_LABELS.review}: check what takes space and what removing it would affect. ${SECTION_LABELS.recovery}: see what was backed up, moved or deleted.`;
  return {
    selector: TOUR_SELECTORS.nav,
    title: "Four places to know",
    body: `${SECTION_LABELS.projects}: find your projects and see what changed. ${reviewAndRecovery} ${SECTION_LABELS.settings}: ${settingsWhat}`
  };
}

/** Replays must never imply that the visible projects are examples. */
export function tourProjectsStep(mode: GuidedTourMode, hasRealProjects: boolean): TourStep {
  return {
    selector: TOUR_SELECTORS.projects,
    title: "Pick a project here",
    body: mode === "replay"
      ? hasRealProjects
        ? "This list stays as you set it up. Filtering or pinning changes only this list, never your folders. Detailed view adds sorting and more filters."
        : "Example projects are listed here until you add your own. Filtering or pinning changes only this list, never your folders."
      : hasRealProjects
        ? "Click a project to open it. The small badges show which AI apps use it, and right-click gives more actions. Typing in the filter only narrows this list; your folders don't change."
        : "Example projects are listed here until you add your own, so you can open one now and look around. Clicking a project only reads it. Once you add a project of your own, these examples are hidden."
  };
}

export function tourWorkspaceStep(hasRealProjects: boolean, fileActions: boolean | null = true): TourStep {
  return {
    selector: TOUR_SELECTORS.workspace,
    title: hasRealProjects ? "Everything about one project" : "One project, up close",
    body: `${hasRealProjects ? "" : "This is an example project. "}What changed shows what your AI tools did. Project docs, Files and AI conversations let you read the project without changing it.${fileActions ? " Editing stays off until you turn it on; then Values changes one setting at a time, and a previous version is saved first." : ""}`
  };
}

export function tourQuickOpenStep(): TourStep {
  return {
    selector: TOUR_SELECTORS.quickOpen,
    title: "Find anything fast",
    body: "Quick open (Ctrl+P) jumps to a project or file by name. Commands (Ctrl+K) finds any action by name. Point at a button to read what it does in the bar at the bottom of the window."
  };
}

/** Where the tour hands over. A replay returns to its starting screen; a first
 *  run with no projects of your own offers Add projects… or Finish, and neither
 *  hides the example projects; otherwise Overview. A first run spotlights the Add
 *  projects button, because that is the control the last step names. */
export function tourOutroStep(mode: GuidedTourMode, hasRealProjects: boolean, withProjectsBody: string): TourStep {
  if (mode === "replay") {
    return {
      title: "That's the tour",
      body: "Close it to return to the screen where you started. You can replay it any time from Settings › Help & tutorials.",
      actionLabel: TOUR_FINISH_LABELS.replay,
      actionHelp: TOUR_FINISH_HELP.replay
    };
  }
  if (hasRealProjects) {
    return {
      selector: TOUR_SELECTORS.addProjects,
      title: "Start with one project",
      body: withProjectsBody,
      actionLabel: TOUR_FINISH_LABELS.overview,
      actionHelp: TOUR_FINISH_HELP.overview
    };
  }
  return {
    selector: TOUR_SELECTORS.addProjects,
    title: "Now add your projects",
    body: "Add projects… lets you choose Find all my projects, which adds the projects your AI apps worked on. Nothing is sent anywhere. Finish keeps the example projects, so you can look around first.",
    actionLabel: TOUR_FINISH_LABELS.addProjects,
    actionHelp: TOUR_FINISH_HELP.addProjects,
    secondaryActionLabel: TOUR_FINISH_LABELS.finish,
    secondaryActionHelp: TOUR_FINISH_HELP.finish
  };
}

/** Skip only closes the tour (App.tsx skipTour). A replay returns to where it
 *  started; a first run goes to Projects › Overview and leaves the example
 *  projects as they were. No way out of the tour hides the examples: the last
 *  step's Add projects… also opens Add projects (App.tsx finishTour). */
export function tourSkipHelp(mode: GuidedTourMode, steps: readonly TourStep[]) {
  if (mode === "replay") return TOUR_FINISH_HELP.replay;
  const examplesStay = steps.at(-1)?.actionLabel === TOUR_FINISH_LABELS.addProjects
    ? ", and the example projects stay until you add your own"
    : "";
  return `Close the tour and go to Projects › Overview${examplesStay}. You can replay it any time from Settings › Help & tutorials.`;
}

/** How a replay treats the example projects (tour review P4, 24 Sep). With no
 *  projects of your own, the replay says "Example projects are listed here" and
 *  opens one, so when they are hidden the replay shows them (automatic: shown while
 *  there are no projects of your own) and hands back the saved choice. App.tsx
 *  closeReplayTour puts that choice back when the replay closes, from Close tour or
 *  the last button. `restore` is undefined when the replay changes nothing. */
export function replayExampleVisibility(
  realProjectCount: number,
  examplesShown: boolean,
  preference: DemoProjectPreference
): { during: DemoProjectPreference; restore: DemoProjectPreference | undefined } {
  if (realProjectCount > 0 || examplesShown) return { during: preference, restore: undefined };
  return { during: null, restore: preference };
}

/** Bumped from v4 when the tour was rewritten in plain words (2026-09-24), so
 *  returning people see the new tour once. */
export function guidedTourStorageKey(edition: GuidedTourEdition) {
  return `codehangar:tutorial-done-v5:${edition}`;
}

export function tourInspectionCopy(fileActions: false | null): string {
  const inspection = "Review & clean shows which files a project shares, which are private and how much space they take.";
  return fileActions === false
    ? `${inspection} This version only checks the files. They stay where they are.`
    : `${inspection} File actions stay off until Code Hangar confirms what this version can do.`;
}

/** First-run onboarding and replay have different destinations and promises. */
export function guidedTourStepCopy(mode: GuidedTourMode, hasRealProjects = false, fileActions: boolean | null = true): readonly TourStep[] {
  const replay = mode === "replay";
  return [
    {
      title: replay ? "A quick refresher" : "Welcome to Code Hangar",
      body: replay
        ? hasRealProjects
          ? "This short tour uses the project you have open. Your files don't change, and when the tour closes, your project, screen and panel layout will be restored."
          : "This short tour uses an example project. Your files don't change, and when the tour closes, your screen and panel layout will be restored."
        : fileActions ? "Code Hangar finds the projects your AI tools worked on and shows what they changed. It helps you free up space, with a way back. Your files never change unless you confirm."
          : "Code Hangar finds the projects your AI tools worked on, shows what changed and lets you see which files take space."
    },
    tourPlacesStep("change the look, get help, choose project folders and protected files, and more.", fileActions),
    tourProjectsStep(mode, hasRealProjects),
    tourWorkspaceStep(hasRealProjects, fileActions),
    {
      selector: TOUR_SELECTORS.safeManage,
      title: "Check before you clean up",
      body: fileActions ? "Review & clean checks what a project shares, what's private and about how much space you could free. Checking changes nothing. Delete files in Review & clean to free up space. If you're not sure yet, move them to a recovery folder instead, then restore them or delete them later in Recovery." : tourInspectionCopy(fileActions)
    },
    tourQuickOpenStep(),
    {
      selector: TOUR_SELECTORS.learning,
      title: "Step-by-step guides for the main tasks",
      body: (fileActions ? "Settings › Help & tutorials has guides for finding projects, reading and editing files, cleaning up and restoring." : "Settings › Help & tutorials has guides for finding projects, reading files and checking what takes space.") + " In a guide, Show this step takes you to the screen that step is about. The Guide button at the top opens the guide for the screen you're on."
    },
    tourOutroStep(mode, hasRealProjects, fileActions
      ? "Pick a project on the left and start with What changed. When you want to free up space, open Review & clean."
      : "Pick a project on the left and start with What changed. Open Review & clean to check what takes space.")
  ];
}

/** First-run copy remains available for static checks and documentation. */
export const TOUR_STEP_COPY = guidedTourStepCopy("first-run");
