import { describe, expect, it } from "vitest";
import { APP_SUPPORT, APP_SUPPORT_PC_NOTICE, appSupportPcValidation, appSupportValidationCopy, matchingAppSupport } from "../app-support";

const KEPT = ["codex", "claude", "cursor", "antigravity", "opencode", "omp", "hermes"];

describe("app support disclosure", () => {
  it("lists exactly the seven apps tested on a real install", () => {
    expect(APP_SUPPORT.map((app) => app.id)).toEqual(KEPT);
    for (const app of APP_SUPPORT) {
      expect(appSupportPcValidation(app.id), app.id).toBe("live");
      expect(appSupportValidationCopy(app.id), app.id).toBe("Yes. Tested on a real install.");
    }
  });

  it("keeps managed connection claims restricted to actual registration hosts", () => {
    expect(APP_SUPPORT.filter((app) => app.managedConnection).map((app) => app.id).sort()).toEqual(["claude", "codex", "cursor"]);
    expect(matchingAppSupport("an-unrecognised-vendor")).toHaveLength(0);
  });

  it("says plainly whether an app was tested, without internal words", () => {
    expect(appSupportValidationCopy("codex")).toBe("Yes. Tested on a real install.");
    // An id not tested on a real install (none is listed today) gets the cautious answer.
    expect(appSupportValidationCopy("not-a-listed-app")).toContain("Not confirmed on a real install");
    expect(APP_SUPPORT_PC_NOTICE).toContain("Each app below says whether it was tested on a real install.");
    for (const id of ["codex", "not-a-listed-app"]) expect(appSupportValidationCopy(id)).not.toMatch(/fixture|synthetic|validat/i);
    expect(APP_SUPPORT_PC_NOTICE).not.toMatch(/fixture|synthetic|validat|product line/i);
  });

  // Owner decisions of 27 Nov 2026: apps never tested on a real install with real data
  // are switched off, not listed (RETIRED_APPS in crates/hangar-discovery).
  it("never lists the switched-off apps, in the catalogue or its search", () => {
    const retired = [
      ["cline", "Cline"], ["roo", "Roo Code"], ["continue", "Continue"], ["windsurf", "Windsurf"],
      ["gemini", "Gemini CLI"], ["zed", "Zed"], ["vscodium", "VSCodium"], ["kilo", "Kilo Code"],
      ["cody", "Sourcegraph Cody"], ["aider", "Aider"], ["vscode", "VS Code"],
      ["vscode_insiders", "VS Code Insiders"], ["copilot", "Copilot"], ["openclaw", "OpenClaw"]
    ] as const;
    const namesApp = (app: { id: string; label: string }, id: string, name: string) =>
      app.id === id || app.label.toLocaleLowerCase().includes(name.toLocaleLowerCase());
    for (const [id, name] of retired) {
      expect(APP_SUPPORT.some((app) => namesApp(app, id, name)), name).toBe(false);
      // A search may still find a card whose text merely uses the word ("continue"),
      // but never a card that is about the switched-off app.
      expect(matchingAppSupport(name).some((app) => namesApp(app, id, name)), name).toBe(false);
    }
  });
});
