// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { LearningCenter, LearningWizardDialog, learningDestinationName, learningStepText, visibleLearningTutorials } from "../views/LearningCenter";
import { CONNECTOR_LEARNING_TUTORIALS, LearningCenter as ConnectorLearningCenter } from "../views/ConnectorLearningCenter";
import { CORE_WORKFLOW_TUTORIALS } from "../views/CoreWorkflowTutorials";
import { AppSupportCatalog } from "../views/AppSupportCatalog";
import { UnsavedDraftsDialog } from "../views/UnsavedDraftsDialog";
import { RemoveProjectDialog, removeProjectContinueBlockReason } from "../views/RemoveProjectDialog";
import { shellOpenImmediateMode } from "../shellOpen";
import type { ProjectSummary } from "../types";

vi.mock("../useDialogFocusTrap", () => ({
  useDialogFocusTrap: () => ({ dialogRef: { current: null }, onDialogKeyDown: () => undefined })
}));

const noop = () => undefined;
const wizardSource = readFileSync(new URL("../views/LearningCenter.tsx", import.meta.url), "utf8");
const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
const project: ProjectSummary = { id: 17, name: "Example", path: "C:\\synthetic\\Example", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" };

function controlsHaveExistingHoverHelp(html: string) {
  const controls = [...html.matchAll(/<(button|input|summary)\b[^>]*>/g)];
  expect(controls.length).toBeGreaterThan(0);
  for (const control of controls) {
    const tag = control[0];
    // Inputs wrapped in a label use the App's established closest(data-help)
    // delegation for both hover and keyboard focus, not a separate tooltip.
    const before = html.slice(0, control.index);
    const labelStart = before.lastIndexOf("<label");
    const labelEnd = before.lastIndexOf("</label>");
    const inherited = labelStart > labelEnd ? before.slice(labelStart).match(/^<label\b[^>]*>/)?.[0] ?? "" : "";
    expect(`${tag}${inherited}`, tag).toMatch(/data-help="[^"]{20,}"/);
    if (/class="[^"]*icon-button/.test(tag)) expect(tag).toMatch(/aria-label="[^"]+"/);
  }
  expect(html).not.toContain('role="tooltip"');
}

describe("learning surfaces use the established status-bar help", () => {
  it("keeps navigation visible over long steps in the dialog and compact guide", () => {
    const css = readFileSync(new URL("../styles.css", import.meta.url), "utf8");
    const footer = [...css.matchAll(/\.learning-dialog > footer\s*\{([^}]+)\}/g)]
      .map((match) => match[1]).find((body) => body.includes("position: sticky")) ?? "";
    expect(footer).toContain("position: sticky");
    expect(footer).toContain("bottom: 0");
    expect(footer).toContain("background: var(--surface)");
    expect(footer).toContain("z-index: 1");
  });

  it("covers every rendered core and Connector guide card and their search/replay controls", () => {
    const common = { completedIds: ["first-steps" as const], onStart: noop, onReplayFirstRun: noop };
    const local = renderToStaticMarkup(createElement(LearningCenter, { ...common, connectorBuild: false }));
    const connector = renderToStaticMarkup(createElement(ConnectorLearningCenter, { ...common, connectorBuild: true }));
    controlsHaveExistingHoverHelp(local);
    controlsHaveExistingHoverHelp(connector);
    expect(local).toContain("Review tutorial again: The basic flow");
    expect(local).toContain('aria-describedby="learning-card-summary-first-steps"');
    expect(connector).toContain("Connect a supported AI app");
    expect(local).toContain("This searches tutorial text, not your project files");
    expect(local).toContain("It doesn&#x27;t mean its steps were done or tested on your projects");
  });

  it("names the actual destination, explains disabled Back and exposes reading progress", () => {
    const html = renderToStaticMarkup(createElement(LearningWizardDialog, {
      tutorialId: "manual-ai-tools", connectorBuild: true, extraTutorials: CONNECTOR_LEARNING_TUTORIALS,
      onClose: noop, onComplete: noop, onOpenDestination: noop
    }));
    controlsHaveExistingHoverHelp(html);
    expect(html).toContain("Show this step: Settings › AI assistance › Set up another AI tool manually");
    // The destination name repeats the real disclosure title the section ref opens.
    expect(appSource).toContain("<strong>Set up another AI tool manually</strong>");
    expect(html).toContain("You are on the first step");
    expect(html).toContain('role="progressbar"');
    expect(html).toContain('aria-valuenow="1"');
    expect(html).toContain('aria-describedby="learning-step-content"');
    expect(wizardSource).toContain('className="learning-expand" onClick={() => setPracticing(false)} data-help=');
    expect(wizardSource).toContain('aria-label="Minimize guide" data-help=');
    expect(wizardSource).toContain('data-help="Resume the guide at the same step.');
  });

  it("shows a Local step's finer points behind More detail, with hover help", () => {
    const html = renderToStaticMarkup(createElement(LearningWizardDialog, {
      tutorialId: "review-and-clean", connectorBuild: false,
      onClose: noop, onComplete: noop, onOpenDestination: noop
    }));
    controlsHaveExistingHoverHelp(html);
    expect(html).toContain('<details class="learning-step-detail">');
    expect(html).toMatch(/<summary data-help="[^"]{20,}">More detail<\/summary>/);
    expect(html).toContain("Checking changes nothing.");
    expect(html).toContain("Show this step: Review &amp; clean");
    expect(wizardSource).toContain("{step.detail ? <details key={step.id} className=\"learning-step-detail\">");
  });

  it("provides meaningful destination help for every current core and Connector step", () => {
    for (const tutorial of visibleLearningTutorials(true, CONNECTOR_LEARNING_TUTORIALS)) {
      for (const step of tutorial.steps) {
        const label = learningDestinationName(step.destination ?? tutorial.destination);
        expect(label.length).toBeGreaterThan(5);
        expect(label).not.toContain("undefined");
      }
    }
    expect(learningDestinationName({ kind: "project", view: "recap" })).toBe("Project › What changed");
    expect(learningDestinationName({ kind: "recovery" })).toBe("Recovery");
    expect(learningDestinationName({ kind: "settings", view: "connector", section: "provider" })).toBe("Settings › AI assistance › Set up Explain with AI");
    // Destinations use the navigation's own names: Projects tools vs Review & clean tools.
    expect(learningDestinationName({ kind: "overview" })).toBe("Projects › Overview");
    expect(learningDestinationName({ kind: "discover", view: "search" })).toBe("Projects › Search inside files");
    expect(learningDestinationName({ kind: "discover", view: "duplicates" })).toBe("Review & clean › Duplicate files");
    expect(learningDestinationName({ kind: "settings", view: "folders" })).toBe("Settings › Project folders");
    expect(learningDestinationName({ kind: "settings", view: "connector", section: "connected-apps" })).toBe("Settings › AI assistance › Connected AI apps");
    expect(appSource).toContain('<h3 id="connected-ai-apps-heading">Connected AI apps</h3>');
    expect(appSource).toContain("<strong>Set up Explain with AI</strong>");
  });

  it("explains that Finish marks reading complete instead of running the workflow", () => {
    const tutorial = CONNECTOR_LEARNING_TUTORIALS.find((guide) => guide.id === "ai-cleanup")!;
    const html = renderToStaticMarkup(createElement(LearningWizardDialog, {
      tutorialId: tutorial.id, connectorBuild: true, extraTutorials: [{ ...tutorial, steps: [tutorial.steps[0]] }],
      onClose: noop, onComplete: noop, onOpenDestination: noop
    }));
    controlsHaveExistingHoverHelp(html);
    expect(html).toContain("Mark this guide as read. No project action is run.");
    expect(html).toContain(">Finish</button>");
  });

  it("keeps the support catalogue explanatory rather than implying discovery or connection", () => {
    const html = renderToStaticMarkup(createElement(AppSupportCatalog, { connectorBuild: true }));
    controlsHaveExistingHoverHelp(html);
    expect(html).toContain("this does not scan, install or connect an app");
    expect(html).toContain("A connection is optional and separate");
    expect(html).toContain("Detection does not prove the app is installed");
  });

  it("continues to feed the existing hover and focus delegation, without parallel tooltips", () => {
    expect(appSource).toContain('closest<HTMLElement>("[data-help]")');
    expect(appSource).toContain("onMouseOver={updateHoverHelp}");
    expect(appSource).toContain("onFocus={updateHoverHelp}");
    expect(wizardSource).not.toContain('role="tooltip"');
  });
});

describe("draft and removal guidance", () => {
  it("gives every draft action help and distinguishes repeated text/value actions for assistive technology", () => {
    const html = renderToStaticMarkup(createElement(UnsavedDraftsDialog, {
      drafts: [{ projectId: 17, nodeId: 1, displayName: "README.md", baseline: "before", text: "draft" }],
      valueDrafts: [{ projectId: 17, nodeId: 2, path: "C:\\synthetic\\package.json", displayName: "package.json", draftCount: 2, conflictCount: 1 }],
      onClose: noop, onOpen: noop, onDiscard: noop, onCopy: noop, onOpenValues: noop, onDiscardValues: noop
    }));
    controlsHaveExistingHoverHelp(html);
    expect(html).toContain('aria-label="Discard unsaved text: README.md in Project 17 (File 1)"');
    expect(html).toContain('aria-label="Discard values for package.json in Project 17 (C:\\synthetic\\package.json)"');
    expect(html).toContain('aria-label="Open unsaved values: package.json in Project 17 (C:\\synthetic\\package.json), 2 unsaved, 1 to check"');
    expect(html).toContain('aria-describedby="unsaved-drafts-description"');
    expect(html).toContain("Your unsaved changes stay; nothing is saved or thrown away.");
  });

  it("covers removal controls including inherited checkbox help and the blocked continue reason", () => {
    const html = renderToStaticMarkup(createElement(RemoveProjectDialog, { project, onCancel: noop, onConfirm: noop }));
    controlsHaveExistingHoverHelp(html);
    expect(html).toContain('aria-describedby="remove-project-app-support"');
    expect(html).toContain("Code Hangar found no AI app it can remove this project from.");
    expect(html).toContain('aria-describedby="remove-project-continue-help"');
    expect(html).toContain('id="remove-project-continue-help" class="muted" role="status"');
    expect(html).toContain("Check your choices, then tick");
  });

  it("explains every existing continuation prerequisite without changing the approval rules", () => {
    const listing = { fromApps: false, fromHangar: true, fromDisk: false };
    expect(removeProjectContinueBlockReason({ ...listing, fromHangar: false }, false, "", "Example")).toContain("Choose at least one");
    expect(removeProjectContinueBlockReason(listing, false, "", "Example")).toContain("tick I've checked the choices above");
    expect(removeProjectContinueBlockReason(listing, true, "", "Example")).toBeNull();
    expect(removeProjectContinueBlockReason({ ...listing, fromDisk: true }, true, "example", "Example")).toContain("same capitalisation");
    expect(removeProjectContinueBlockReason({ ...listing, fromDisk: true }, true, " Example ", "Example")).toBeNull();
  });

  it("keeps the original disabled predicate for every selection and acknowledgement combination", () => {
    for (const fromApps of [false, true]) for (const fromHangar of [false, true]) for (const fromDisk of [false, true]) {
      for (const acknowledged of [false, true]) for (const typed of ["", "Example", "example", " Example "]) {
        const originalDisabled = (!fromApps && !fromHangar && !fromDisk) || !acknowledged || (fromDisk && typed.trim() !== "Example");
        expect(removeProjectContinueBlockReason({ fromApps, fromHangar, fromDisk }, acknowledged, typed, "Example") !== null).toBe(originalDisabled);
      }
    }
  });
});

describe("Windows opening tutorial matches the existing file/folder distinction", () => {
  it("teaches immediate unknown-file Viewer and only offers root choices for unknown folders", () => {
    const step = CORE_WORKFLOW_TUTORIALS.find((guide) => guide.id === "viewer-and-navigation")!.steps.find((item) => item.id === "unknown-item")!;
    const text = learningStepText(step);
    expect(step.body).toContain("An unknown file opens straight away in Viewer.");
    // Viewer can edit now (after the person turns editing on), so the guide no longer calls it read-only.
    expect(step.body).not.toContain("read-only");
    expect(text).toContain("checks whether it belongs to one of your projects and moves it there if it does");
    expect(text).toContain("Viewer adds nothing to your projects and scans nothing");
    expect(step.body).toContain("An unknown folder offers Read it in Viewer, Add it as a project or Pick the project folder myself");
    expect(shellOpenImmediateMode({ knownProjectRoot: null, targetKind: "file" })).toBe("viewer");
    expect(shellOpenImmediateMode({ knownProjectRoot: null, targetKind: "folder" })).toBeNull();
  });
});
