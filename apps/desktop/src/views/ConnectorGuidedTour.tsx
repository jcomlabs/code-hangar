import { useContext } from "react";
import { FileActionsHelpContext } from "../fileActionsHelp";
import { GuidedTour } from "./GuidedTourSpotlight";
import {
  TOUR_SELECTORS,
  tourInspectionCopy,
  tourOutroStep,
  tourPlacesStep,
  tourProjectsStep,
  tourQuickOpenStep,
  tourWorkspaceStep,
  type GuidedTourMode,
  type TourFinishChoice,
  type TourStep
} from "./GuidedTour";
import type { DialogReturnFocus } from "../dialogFocus";

export const CONNECTOR_SETTINGS_TOUR_SELECTOR = "[data-tour=\"tour-connector-settings\"]";

// The shared steps come from GuidedTour.tsx so both tours name the same labels.
// Only the AI steps below are Connector copy; they stay in this Connector-only
// chunk so the Local bundle never carries them.
export function connectorGuidedTourStepCopy(mode: GuidedTourMode, hasRealProjects = false, fileActions: boolean | null = true): readonly TourStep[] {
  const replay = mode === "replay";
  return [
    {
      title: replay ? "A quick refresher" : "Welcome to Code Hangar AI Connector",
      body: replay
        ? hasRealProjects
          ? "This short tour covers this version, AI included. Your files don't change, and when the tour closes, your project, screen and panel layout will be restored."
          : "This short tour covers this version, AI included, using an example project. Your files don't change, and when the tour closes, your screen and panel layout will be restored."
        : "Code Hangar finds the projects you worked on with your AI tools and lets you see and manage them. This version includes AI help, off until you set it up."
    },
    tourPlacesStep("change the look, get help, choose project folders, set up AI assistance and more.", fileActions),
    tourProjectsStep(mode, hasRealProjects),
    tourWorkspaceStep(hasRealProjects, fileActions),
    {
      selector: CONNECTOR_SETTINGS_TOUR_SELECTOR,
      title: "Choose how AI helps",
      body: "In Settings › AI assistance: AI that explains your code, and a second opinion before you remove files. Both stay off until you set them up."
    },
    {
      selector: TOUR_SELECTORS.safeManage,
      title: "Cleanup stays your decision",
      body: fileActions ? "Review & clean shows what a project shares, what's private and how much space you could free. Checking changes nothing. Files are deleted or moved only when you confirm, and moved files can be put back from Recovery. AI answers are only advice: they never move or delete anything." : tourInspectionCopy(fileActions)
    },
    tourQuickOpenStep(),
    {
      selector: TOUR_SELECTORS.learning,
      title: "Step-by-step guides for the main tasks",
      body: "Settings › Help & tutorials holds the guides, each one a few short steps. In a guide, Show this step takes you to the screen that step is about. The Guide button at the top opens the guide for the screen you're on."
    },
    tourOutroStep(mode, hasRealProjects, "Pick a project on the left and start with What changed. Once Explain with AI is set up, right-click a file and choose Explain file with AI when something is unclear. " + (fileActions ? "To free up space, open Review & clean." : "To check what takes space, open Review & clean."))
  ];
}

export function connectorGuidedTourSteps(
  mode: GuidedTourMode,
  hasRealProjects: boolean,
  selectExample: () => void,
  openConnectorSettings: () => void,
  openLearningCenter: () => void,
  fileActions: boolean | null = true
): TourStep[] {
  return connectorGuidedTourStepCopy(mode, hasRealProjects, fileActions).map((step) => {
    if (step.selector === CONNECTOR_SETTINGS_TOUR_SELECTOR) {
      return { ...step, before: openConnectorSettings };
    }
    if (step.selector === TOUR_SELECTORS.learning) {
      return { ...step, before: openLearningCenter };
    }
    if (step.selector === TOUR_SELECTORS.workspace || step.selector === TOUR_SELECTORS.safeManage) {
      return { ...step, before: selectExample };
    }
    return { ...step };
  });
}

export function ConnectorGuidedTour({
  mode,
  hasRealProjects,
  selectExample,
  openConnectorSettings,
  openLearningCenter,
  returnFocus,
  onFinish,
  onSkip
}: {
  mode: GuidedTourMode;
  hasRealProjects: boolean;
  selectExample: () => void;
  openConnectorSettings: () => void;
  openLearningCenter: () => void;
  returnFocus?: DialogReturnFocus;
  onFinish: (choice?: TourFinishChoice) => void;
  onSkip: () => void;
}) {
  const fileActions = useContext(FileActionsHelpContext);
  const steps = connectorGuidedTourSteps(mode, hasRealProjects, selectExample, openConnectorSettings, openLearningCenter, fileActions);
  return (
    <GuidedTour
      steps={steps}
      mode={mode}
      productName="Code Hangar AI Connector"
      returnFocus={returnFocus}
      onFinish={onFinish}
      onSkip={onSkip}
    />
  );
}
