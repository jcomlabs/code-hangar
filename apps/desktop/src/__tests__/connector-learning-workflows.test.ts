import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { CODEX_GUIDE_GOES_TO, CONNECTOR_LEARNING_TUTORIALS, LearningWizardDialog } from "../views/ConnectorLearningCenter";
import { learningTutorial, visibleLearningTutorials, type LearningTutorialId } from "../views/LearningCenter";
import { AI_SOURCE_OPTION } from "../views/aiOptionCopy";

const guide = (id: LearningTutorialId) => CONNECTOR_LEARNING_TUTORIALS.find((tutorial) => tutorial.id === id)!;
const text = (id: LearningTutorialId) => guide(id).steps.map((step) => `${step.title} ${step.body}`).join(" ");
const routes = (id: LearningTutorialId) => guide(id).steps.map((step) => step.destination ?? guide(id).destination);
const ids = (id: LearningTutorialId) => guide(id).steps.map((step) => step.id);
const settingsRoute = (section: "connected-apps" | "manual-tools" | "provider" | "second-opinion") => ({ kind: "settings", view: "connector", section });
const filesRoute = { kind: "project", view: "files" };
const source = (file: string) => readFileSync(new URL(`../${file}`, import.meta.url), "utf8") as string;
const settings = source("views/SettingsView.tsx");
const provider = source("views/AiAssist.tsx");
const rewrite = source("views/RewriteDialog.tsx");
const app = source("App.tsx");
const usage = source("views/AiUsageMeter.tsx");
const accessDialog = source("views/project-center/ChangeAccessDialog.tsx");
const jev = source("views/DecisionProviderReview.tsx");
const deleteRequest = source("views/FinalRemovalRequestNotice.tsx");

describe("connector tutorial routes and exact controls", () => {
  it("keeps supported-host setup on the host disclosure, with project/Connect/verify/Disconnect order", () => {
    expect(routes("connected-ai-apps")).toEqual(Array(7).fill(settingsRoute("connected-apps")));
    expect(app).toContain('id="learning-connected-apps"');
    expect(app).toContain("Connect a supported AI app");
    const host = text("connected-ai-apps");
    for (const control of ["Step 1: Choose which projects the app may see", "Find project", "Step 2: Connect an app", "Connect", "Connected", "Disconnect", "Cannot read app settings", "Requests waiting for your approval", "Approve…", "Reject", "Pause all AI changes", "Let AI apps write comments", "Let AI apps make changes"]) {
      expect(host).toContain(control);
      expect(settings).toContain(control);
    }
    // The order is pinned by stable step ids, and each indexOf is proven present first,
    // so a renamed label can't make the order check pass by returning -1.
    expect(ids("connected-ai-apps")).toEqual(["find-app", "choose-projects", "connect", "check", "reading-only", "answer-request", "disconnect"]);
    expect(host.indexOf("Step 1: Choose which projects")).toBeGreaterThanOrEqual(0);
    expect(host.indexOf("Step 1: Choose which projects")).toBeLessThan(host.indexOf("Step 2: Connect an app"));
    expect(host.indexOf("look for Code Hangar in its tools")).toBeGreaterThan(host.indexOf("Step 2: Connect an app"));
    expect(host).toContain("no projects ticked never means all projects");
    expect(host).toContain("Reload or restart that app if it requires it");
    expect(host).toContain("It does not prove that app has used the connection yet");
    // Connect grants every scope (owner decision 13 Nov 2026); private files still wait for a yes.
    expect(host).toContain("file contents included");
    expect(host).toContain("Private files such as .env or keys stay hidden unless you say yes");
    expect(host).not.toContain("Create access key");
    expect(host).not.toContain("Copy access key");
    expect(host).not.toContain("Allow reading for 10 minutes");
  });

  it("teaches manual scope/token/grant/activity/revoke controls only on their actual path", () => {
    expect(routes("manual-ai-tools")).toEqual([
      ...Array(5).fill(settingsRoute("manual-tools")), filesRoute, settingsRoute("manual-tools"), settingsRoute("connected-apps"), settingsRoute("manual-tools")
    ]);
    expect(app).toContain('id="learning-manual-tools"');
    expect(app).toContain("Set up another AI tool manually");
    const manual = text("manual-ai-tools");
    expect(manual).toContain("Set up another AI tool manually");
    for (const control of ["1. Add the tool", "What this tool may do", "See project files and folders", "Read file contents", "Which projects it may see", "Create access key", "2. Paste these into", "Copy both", "Copy access key", "Copy connection address", "I stored it", "Tools with an access key", "Temporary access to open file", "Allow reading for 10 minutes", "Requests made by these tools", "Remove access", "Remove from list"]) {
      expect(manual).toContain(control);
      expect(settings).toContain(control);
    }
    // The heading ends with the tool's name, so the guide names that placeholder instead of stopping mid-label.
    expect(settings).toContain("2. Paste these into {credential.agent.name}");
    expect(manual).toContain("2. Paste these into (your tool's name)");
    expect(manual).toContain("only once");
    expect(manual).toContain("ten minutes");
    expect(manual).toContain("it is not a one-use password");
    expect(manual).toContain("No projects ticked means no access, not access to everything");
    expect(manual).toContain("Private and protected contents stay hidden");
    expect(manual).toContain("File contents and answers are not stored in this activity list");
    expect(manual).toContain("Remove from list then takes it off this list, and its request history stays");
    expect(manual).toContain("does not choose or share anything");
  });

  it("routes provider setup to the opened provider disclosure before file/project AI use", () => {
    // Settings and usage merged into 7 settings steps (was 8): Save and Test became one "Test and save" step.
    expect(routes("ai-explain")).toEqual([
      ...Array(7).fill(settingsRoute("provider")), ...Array(3).fill(filesRoute), { kind: "project", view: "context" }, { kind: "project", view: "recap" }
    ]);
    const explain = text("ai-explain");
    // The options are quoted from the one place their words live, side by side .
    for (const option of ["off", "local", "api", "codex"] as const) {
      expect(explain).toContain(AI_SOURCE_OPTION[option]);
      expect(provider).toContain(`<option value="${option}">{AI_SOURCE_OPTION.${option}}</option>`);
    }
    for (const control of ["Where answers come from", "AI model on your PC", "Find local AI programs on this PC", "Use", "Installed Codex program (codex.exe)", "Address of your local AI program (URL)", "Request format your AI program uses", "Model", "Save key", "Refresh models", "Test and save", "Test without saving", "Save", "Remove", "Stop Codex request", "See exactly what will be sent", "Model (this request only)", "Explanation style", "Send for explanation", "Send for a list of risks", "Cancel"]) {
      expect(explain).toContain(control);
      expect(provider).toContain(control);
    }
    for (const control of ["AI use since Code Hangar opened", "Warn after", "No usage warning", "Reset usage estimate"]) {
      expect(explain).toContain(control);
      expect(usage).toContain(control);
    }
    for (const menu of ["Explain file with AI", "Explain selected text with AI"]) {
      expect(explain).toContain(menu);
      expect(app).toContain(`label: "${menu}"`);
    }
    expect(explain).toContain("Windows Credential Manager");
    expect(explain).toContain("A chat app subscription isn't an API key");
    expect(explain).toContain("No service is preferred: pick the one you use");
    expect(explain).toContain("saving also asks that service for its model list");
    expect(explain).toContain("Test without saving only tests; it doesn't save them");
    expect(explain).toContain("Show this step opens Files but does not choose or send a file");
    expect(explain).toContain("send right away, without the See exactly what will be sent step");
    // Where Codex sends text is said in the Codex step without naming the service: the guide
    // is shown whatever option is picked (#17). The send button, shown only while the Codex
    // option is in use, names it.
    const codexStep = guide("ai-explain").steps.find((step) => step.id === "codex")!;
    expect(codexStep.body).toContain(CODEX_GUIDE_GOES_TO);
    expect(CODEX_GUIDE_GOES_TO).toBe("Codex sends the text you approve over the internet to the service you signed in to, so this isn't offline.");
    // The whole guide names ChatGPT or OpenAI only inside the option label it quotes.
    expect(explain.replaceAll(AI_SOURCE_OPTION.codex, "")).not.toMatch(/ChatGPT|OpenAI/);
    expect(explain).toContain(`Choose ${AI_SOURCE_OPTION.codex}`);
    expect(explain).toContain("Summarize with AI…");
    expect(source("views/ProjectAiSummary.tsx")).toContain("Summarize with AI…");
    expect(explain).toContain("Explain these changes with AI");
    expect(source("views/RecapAiLayer.tsx")).toContain("Explain these changes with AI");
  });

  it("teaches selected proposals as a separate request/review/apply/undo workflow", () => {
    expect(routes("ai-corrections")).toEqual([settingsRoute("provider"), ...Array(6).fill(filesRoute)]);
    const corrections = text("ai-corrections");
    for (const control of ["Suggest a change to this selection", "In plain language, what should change?", "Suggestion style", "Small, easy to follow", "Precise, for technical readers", "Prepare suggestion (sends now)", "Prepare again (sends now)", "What would change", "Selected now", "Proposed", "I've read the text before and after and want to save the change", "Save this suggestion", "Suggestion saved", "Undo this AI change", "Done"]) {
      expect(corrections).toContain(control);
      expect(rewrite).toContain(control);
    }
    expect(app).toContain('label: changesUnlocked ? "Suggest a change" : "Suggest a change (editing is off)"');
    expect(corrections).toContain("Suggest a change (editing is off)");
    for (const control of ["Turn on editing for this project", "Turn on editing", "Keep editing off"]) {
      expect(corrections).toContain(control);
      expect(accessDialog).toContain(control);
    }
    expect(corrections).toContain("sends the selected text and your instruction as soon as you click it");
    expect(corrections).toContain("without the See exactly what will be sent step");
    expect(corrections).toContain("does not write the file");
    expect(corrections).toContain("A previous version is saved first");
    expect(corrections).toContain("refuses text that appears more than once");
    expect(corrections).toContain("Cancelling keeps the saved change");
    // The manual text editor's save button is not on this path.
    expect(corrections).not.toContain("Save this change");
  });

  it("distinguishes connected apps from the CLI cleanup harness and sends final recovery guidance to Recovery", () => {
    expect(routes("ai-cleanup")).toEqual([
      { kind: "review" }, { kind: "review" }, { kind: "review" }, settingsRoute("second-opinion"), settingsRoute("provider"), filesRoute, ...Array(4).fill(settingsRoute("connected-apps")), { kind: "recovery" }
    ]);
    const cleanup = text("ai-cleanup");
    for (const action of ["Requests waiting for your approval", "Approve…", "Reject", "Cancel"]) {
      expect(cleanup).toContain(action);
      expect(settings).toContain(action);
    }
    for (const boundary of [
      "file contents included, and read comments",
      "works through the code-hangar command",
      "A supported connected app can ask you to change a protected comment, which doesn't happen until you approve it here. It can also ask you to type an AI key: Windows' own key window opens, and the app never sees the key.",
      "A paired CLI profile can first run a fresh cleanup check",
      "it can never approve or carry out a delete itself",
      "Windows shows you the exact list before anything is deleted"
    ]) {
      expect(cleanup).toContain(boundary);
    }
    expect(settings).toContain("Files with secrets, files other projects use and open files are never deleted");
    expect(settings).toContain("An AI app can never change its own permissions or these switches");
    expect(settings).toContain("Where AI requests go");
    expect(settings).not.toContain("No tool can ask for a permanent delete");
    // The Recovery step quotes the Local guide by its exact current title.
    const recoveryGuide = learningTutorial("recovery", false);
    expect(recoveryGuide).not.toBeNull();
    expect(cleanup).toContain(`The guide ${recoveryGuide!.title} in Help & tutorials`);
    for (const control of ["Ask for a second opinion", "See exactly what will be sent", "Send to Jev", "Stop waiting", "Check this yourself"]) {
      expect(cleanup).toContain(control);
      expect(jev).toContain(control);
    }
    expect(cleanup).toContain("For a link hold, an AI answer is advice only and cannot pass the hold");
    expect(cleanup).toContain("make that local choice yourself and still confirm the action");
    expect(cleanup).toContain("Check file for risks with AI");
    expect(app).toContain('label: "Check file for risks with AI"');
    for (const control of ["Review in Recovery", "Mark as handled"]) {
      expect(cleanup).toContain(control);
      expect(deleteRequest).toContain(control);
    }
    expect(cleanup).not.toContain("Delete permanently");
    expect(cleanup).toContain("None of those request controls deletes anything");
    expect(settings).not.toContain("Type DELETE to confirm");
    // Settings may define the words in its glossary, but the connected-app requests offer
    // no permanent-delete control: an app's request to delete for good can only be rejected there.
    const connectedApps = settings.slice(settings.indexOf("export function SettingsConnectedAppsView"), settings.indexOf("function fontSizeLabel"));
    expect(connectedApps).toContain("Requests waiting for your approval");
    expect(connectedApps).not.toContain("Delete permanently");
    // The glossary entry is the only allowed mention of the words anywhere in Settings: any
    // other form (button text, "Delete permanently…", a label: string, a ternary) fails here.
    // A second legitimate mention has to update this count on purpose.
    expect(settings).toContain('["Delete permanently", "Removes copies from a recovery folder for good.');
    expect(settings.match(/Delete permanently/g) ?? []).toHaveLength(1);
    expect(cleanup).toContain("Cancel leaves the request pending");
    expect(cleanup).toContain("Do not tick an exception just to finish a tutorial");
    expect(cleanup).toContain("never approves, sends or performs a cleanup action");
    expect(cleanup).toContain("not proof that a file can be removed");
    expect(cleanup).toContain("cannot certify that disk space was freed");
  });

  it("keeps all six guides Connector-only and renders teaching without invoking actions", () => {
    expect(CONNECTOR_LEARNING_TUTORIALS.map((tutorial) => tutorial.id)).toEqual([
      "ai-explain", "connected-ai-apps", "manual-ai-tools", "learn-code", "ai-corrections", "ai-cleanup"
    ]);
    expect(CONNECTOR_LEARNING_TUTORIALS.every((tutorial) => tutorial.connectorOnly)).toBe(true);
    const local = new Set(visibleLearningTutorials(false, CONNECTOR_LEARNING_TUTORIALS).map((tutorial) => tutorial.id));
    for (const tutorial of CONNECTOR_LEARNING_TUTORIALS) {
      expect(local.has(tutorial.id)).toBe(false);
      const onClose = vi.fn();
      const onComplete = vi.fn();
      const onOpenDestination = vi.fn();
      const html = renderToStaticMarkup(createElement(LearningWizardDialog, { tutorialId: tutorial.id, connectorBuild: true, onClose, onComplete, onOpenDestination }));
      expect(html).toContain('role="dialog"');
      expect(html).toContain("Show this step");
      expect(html).toContain(tutorial.steps[0].title);
      expect(onClose).not.toHaveBeenCalled();
      expect(onComplete).not.toHaveBeenCalled();
      expect(onOpenDestination).not.toHaveBeenCalled();
    }
    for (const tutorial of CONNECTOR_LEARNING_TUTORIALS) {
      const stepIds = tutorial.steps.map((step) => step.id);
      expect(new Set(stepIds).size, tutorial.id).toBe(stepIds.length);
      expect(stepIds.every((id) => /^[a-z][a-z0-9-]*$/.test(id)), tutorial.id).toBe(true);
    }
    const everything = CONNECTOR_LEARNING_TUTORIALS.map((tutorial) => `${tutorial.title} ${tutorial.summary} ${tutorial.destinationLabel} ${tutorial.steps.map((step) => `${step.title} ${step.body}`).join(" ")}`).join(" ");
    for (const retired of ["Configure a local tool manually", "Read-only mode", "Review exactly what is sent", "Test provider", "Find local models", "Projects for the next connection", "Requests awaiting your approval", "Choose holding folder", "Remove entry", "Allowed projects", "Add a compatible tool", "Check send", "Anchored notes", "Apply this one change", "Change applied", "Changes locked", "Jev — structured decisions", "Ask Jev about removal", "Send this evidence to Jev", "Ask Jev for a second opinion", "Preview Jev request", "Codex (your ChatGPT sign-in)", "Review AI summary request", "Register a manual"]) {
      expect(everything, retired).not.toContain(retired);
    }
    const content = source("views/ConnectorLearningCenter.tsx");
    expect(content).not.toContain("import { api }");
    expect(content).not.toContain("requireConnectorApi");
    expect(content).not.toContain("onRegister(");
    expect(content).not.toContain("onApply(");
  });
});
