import { describe, expect, it } from "vitest";
import ts from "typescript";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { CONNECTOR_LEARNING_TUTORIALS } from "../views/ConnectorLearningCenter";

const source = (file: string) => readFileSync(new URL(`../views/${file}`, import.meta.url), "utf8") as string;
const guide = (id: string) => CONNECTOR_LEARNING_TUTORIALS.find((tutorial) => tutorial.id === id)!;

function controlsWithHelp(file: string, exportedSection?: string) {
  const content = source(file);
  const start = exportedSection ? content.indexOf(`export const ${exportedSection} =`) : 0;
  if (start < 0) throw new Error(`Missing section ${exportedSection}`);
  const tree = ts.createSourceFile(file, content.slice(start), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const controls: { label: string; help: string | null }[] = [];
  const help = (attributes: ts.JsxAttributes) => {
    const value = attributes.properties.find((attribute): attribute is ts.JsxAttribute => ts.isJsxAttribute(attribute) && attribute.name.getText(tree) === "data-help");
    return value?.initializer?.getText(tree) ?? null;
  };
  const visit = (node: ts.Node) => {
    if (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) {
      const tag = node.tagName.getText(tree);
      if (["button", "input", "select", "textarea", "summary"].includes(tag)) {
        let explanation = help(node.attributes);
        // The existing App hover/focus handler inherits label help. Require an
        // action-specific label, not an unrelated generic section description.
        for (let parent = node.parent; !explanation && parent; parent = parent.parent) {
          if (ts.isJsxElement(parent) && parent.openingElement.tagName.getText(tree) === "label") explanation = help(parent.openingElement.attributes);
        }
        controls.push({ label: `${file}:${tree.getLineAndCharacterOfPosition(node.getStart(tree)).line + 1} ${tag}`, help: explanation });
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(tree);
  return controls;
}

describe("AI learning instructions and existing status-bar help", () => {
  it("explains each provider-setup control instead of inheriting the generic card introduction", () => {
    const controls = controlsWithHelp("AiAssist.tsx", "AiAssistKeyCard");
    expect(controls.length).toBeGreaterThanOrEqual(12);
    for (const control of controls) expect(control.help?.length ?? 0, control.label).toBeGreaterThan(40);
    const provider = source("AiAssist.tsx").split("export const AiAssistKeyCard =")[1];
    expect(provider).toContain('aria-label="API key"');
    expect(provider).toContain("also request its model list; no project text is sent");
    expect(provider).toContain("without saving it. No project file is sent; an API test may consume paid tokens");
    expect(provider).toContain("Test and Refresh models only contact the address you enter");
  });

  it("covers actual controls in every collapsed, loaded, asking, glossary and note-deletion JSX branch", () => {
    const controls = [...controlsWithHelp("AiLearningTools.tsx"), ...controlsWithHelp("AiUsageMeter.tsx")];
    expect(controls.length).toBeGreaterThanOrEqual(20);
    for (const control of controls) expect(control.help?.length ?? 0, control.label).toBeGreaterThan(40);
    expect(source("AiLearningTools.tsx")).not.toContain('role="tooltip"');
    expect(source("AiUsageMeter.tsx")).not.toContain('role="tooltip"');
  });

  it("starts the walkthrough in full-file Explain and moves selected-text notes to a separate explicit step", () => {
    const steps = guide("learn-code").steps;
    expect(steps[0].id).toBe("whole-file");
    expect(steps[0].body).toContain("choose Explain file with AI");
    expect(steps[0].body).toContain("only for a whole-file explanation, not Explain selected text with AI");
    expect(steps[0].body).toContain("close it and choose Explain file with AI for the whole file");
    const notes = steps.find((step) => step.id === "notes")!;
    expect(notes.body).toContain("For this separate workflow");
    const ui = source("AiLearningTools.tsx");
    // The note controls the guide names are the ones on screen (the bin button's title is "Delete note").
    for (const control of ["Explain selected text with AI", "My notes on this file", "Note for this selection", "Add note", "Delete this local note permanently", "Delete note", "Cancel"]) {
      expect(notes.body).toContain(control);
      expect(ui).toContain(control);
    }
    expect(notes.body).toContain("never sent to AI");
    expect(notes.body).toContain("Deleting a note never changes the file");
    expect(ui).toContain('target.kind === "file" ? (');
    expect(ui).toContain('target.kind === "file" && walkthrough?.sections.length');
    expect(ui).toContain('target.kind === "text" ? (');
  });

  it("states exactly when learning sends happen without inventing a request-disclosure dialog", () => {
    const steps = guide("learn-code").steps;
    const walkthrough = steps.find((step) => step.id === "walkthrough")!.body;
    const follow = steps.find((step) => step.id === "ask-section")!.body;
    expect(walkthrough).toContain("without contacting your AI");
    expect(walkthrough).toContain("Walk through selected (sends now) sends the ticked parts right away");
    expect(walkthrough).toContain("without the See exactly what will be sent step");
    expect(walkthrough).toContain("untick a few parts");
    expect(follow).toContain("Prepare question checks that part for private content");
    expect(follow).toContain("without contacting your AI");
    expect(follow).toContain("It isn't the exact request");
    expect(follow).toContain("Ask (sends now) sends the part, your question and the earlier answers");
    expect(follow).toContain("up to three questions in a row about one part");
    expect(follow).toContain("Reading a walkthrough answer first is optional");
    const ui = source("AiLearningTools.tsx");
    for (const control of ["Walk me through this file", "Walk through selected (sends now)", "Ask about one section", "Prepare question", "Ask (sends now)"]) {
      expect(walkthrough + follow).toContain(control);
      expect(ui).toContain(control);
    }
    expect(ui).toContain("const text = await api.aiWalkthroughFile");
    // Both go straight to the API; the answer is kept only for the section it was asked about.
    expect(ui).toContain("await settleForSection(section, () => followSectionRef.current, () => api.aiFollowUpPreview(");
    expect(ui).toContain("await settleForSection(section, () => followSectionRef.current, () => api.aiFollowUp(");
  });

  it("teaches the real process-wide advisory meter, local reset and retained cap at its provider destination", () => {
    const tutorial = guide("ai-explain");
    const step = tutorial.steps.find((item) => item.id === "usage")!;
    expect(step.destination ?? tutorial.destination).toEqual({ kind: "settings", view: "connector", section: "provider" });
    for (const text of ["AI use since Code Hangar opened", "Warn after", "No usage warning", "Reset usage estimate", "not a hard stop", "keeps the warning choice", "not charges at your AI service", "across all projects since Code Hangar opened", "no prompts or answers", "resets when you close Code Hangar"]) expect(step.body).toContain(text);
    const meter = source("AiUsageMeter.tsx");
    expect(meter).toContain("does not block sends");
    expect(meter).toContain("keeping the selected warning cap");
    const backend = readFileSync(new URL("../../../../crates/hangar-ai/src/lib.rs", import.meta.url), "utf8") as string;
    const reset = backend.slice(backend.indexOf("fn reset(&mut self)"), backend.indexOf("fn usage_store()"));
    expect(reset).toContain("self.request_count = 0");
    expect(reset).toContain("self.estimated_input_tokens = 0");
    expect(reset).not.toContain("self.soft_cap_tokens");
    expect(backend).toContain("The projection does");
    expect(backend).toContain("not reserve or block anything");
  });
});
