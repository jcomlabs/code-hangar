// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { LEARNING_TUTORIALS, learningStepText } from "../views/LearningCenter";

const source = ts.createSourceFile("App.tsx", readFileSync(new URL("../App.tsx", import.meta.url), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
const declaration = source.statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === "workspaceTutorialId");
if (!declaration) throw new Error("The real workspaceTutorialId declaration is missing");
const compiled = ts.transpileModule(declaration.getText(source).replace(/^export\s+/, ""), { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
const route = new Function(`${compiled}; return workspaceTutorialId;`)() as (view: string, project: string, discover: string, settings: string, connector: boolean) => string;

describe("Guide this area uses the actual operational tutorial", () => {
  it("teaches File links controls in Connections and transcript controls in Sessions", () => {
    const id = route("project", "connections", "projects", "appearance", true);
    expect(id).toBe("project-workspace");
    const guide = LEARNING_TUTORIALS.find(item => item.id === id)!;
    expect(guide.steps.filter(step => step.destination?.kind === "project" && step.destination.view === "connections")).toHaveLength(4);
    expect(guide.steps.map(learningStepText).join(" ")).toContain("Load all items");
    expect(route("project", "sessions", "projects", "appearance", true)).toBe("sessions-and-connections");
  });
  it("retains the remaining contextual routes and edition separation", () => {
    expect(route("project", "files", "projects", "appearance", true)).toBe("files-and-editing");
    expect(route("project", "recap", "projects", "appearance", true)).toBe("what-changed");
    expect(route("settings", "context", "projects", "folders", true)).toBe("scan-maintenance");
    expect(route("settings", "context", "projects", "connector", true)).toBe("connected-ai-apps");
    expect(route("settings", "context", "projects", "connector", false)).toBe("appearance-and-windows");
    expect(route("recovery", "context", "projects", "appearance", true)).toBe("recovery");
  });
});
