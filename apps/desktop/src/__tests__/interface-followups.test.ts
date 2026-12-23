// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { withAutomationPanelError } from "../automationPanelErrors";
import { aiRequestModel } from "../views/AiRequestSummary";

const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

describe("the model line of What will be sent", () => {
  it("names the model the settings give, and otherwise who picks it", () => {
    expect(aiRequestModel("api", "gpt-test")).toBe("gpt-test");
    expect(aiRequestModel("local", "")).toBe("The model set in your AI program");
    expect(aiRequestModel("api", null)).toBe("Your AI service's default model");
    expect(aiRequestModel("codex", "")).toBe("The model set in Codex");
  });
});

describe("the CLI and Manual setup panels", () => {
  it("keep their own error, so one panel's failure isn't shown in the other", () => {
    const empty = { cli: null, manual: null };
    expect(withAutomationPanelError(empty, "cli", "Couldn't pair")).toEqual({ cli: "Couldn't pair", manual: null });
    expect(withAutomationPanelError({ cli: "Couldn't pair", manual: null }, "manual", null)).toEqual({ cli: "Couldn't pair", manual: null });
    // A load neither panel asked for affects both lists.
    expect(withAutomationPanelError(empty, "both", "Couldn't load")).toEqual({ cli: "Couldn't load", manual: "Couldn't load" });
    expect(appSource).toContain("error={automationErrors.cli}");
    expect(appSource).toContain("error={automationErrors.manual}");
  });

  it("describe Remove from list in the same words", () => {
    const settings = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;
    const sentence = "Its access is already removed, and its past requests stay in the activity list.";
    expect(settings.split(sentence).length - 1).toBe(2);
    expect(settings).not.toContain("revocation check");
  });
});
