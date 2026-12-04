// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

import { commentsPanelHint } from "../comments";
import { CommentsPanel } from "../views/CommentsPanel";
import { fixtureApi } from "../fixtures";

// Regression guard for the owner's hard promise: the BASE (Local) edition UI must be completely
// clean of references to the app's OWN AI capabilities. The app's SUBJECT — the AI-coding apps it
// inventories (Claude, Codex, Cursor, Antigravity, Hermes) — is legitimate and stays everywhere;
// what must never surface in base is the app's own AI features. These phrases only ever name the
// latter, so they must not render while the AI Connector edition is inactive (connectorBuild=false,
// i.e. security.activeFeatures does NOT include "agent_automation").
//
// Under vitest MODE is "test", which every module treats as the AI Connector edition. So this list
// only sees Local text where a test renders with connectorBuild=false or re-imports a module in the
// Local mode (see "Local edition text" below). The built-bundle check in
// scripts/check-frontend-edition.mjs is the real guard for the Local edition; its connectorMarkers
// must contain every OWN_AI_BUNDLE_MARKERS phrase (pinned below).
const OWN_AI_BUNDLE_MARKERS = [
  "Explain with AI",
  "Summarize with AI",
  "connected AI apps",
  "Connected AI apps",
  "Suggest a change",
  "Jev ",
  "Jev-compatible",
  "Second opinion",
  // The name of the AI entry Explain with AI uses .
  "General AI",
  "Pause all AI changes",
  "Let AI apps",
  "sent to AI",
  "sending to AI",
  "AI settings",
  "AI and system",
  "AI Connector"
];
const FORBIDDEN_OWN_AI = [
  ...OWN_AI_BUNDLE_MARKERS,
  // Retired names; the Connector bundle no longer carries them, so they can't be bundle markers.
  "AI Assist",
  "Review AI summary request",
  // "Jev" without the space catches it at the end of a sentence too.
  "Jev",
  // "Explain this" also starts the Local, non-AI "Explain this folder", so only vitest checks it.
  "Explain this",
  "Rewrite this",
  "AI provider",
  "AI app integration",
  "AI Connector",
];

function assertClean(label: string, text: string) {
  for (const phrase of FORBIDDEN_OWN_AI) {
    expect(text.includes(phrase), `${label} leaked own-AI copy: "${phrase}"`).toBe(false);
  }
}

describe("base edition comments hint", () => {
  it("omits the connected-AI-apps clause in the base edition", () => {
    const hint = commentsPanelHint(false);
    expect(hint).toBe(
      "Your notes on this item, saved encrypted on this PC. They're never sent anywhere."
    );
    assertClean("commentsPanelHint(false)", hint);
  });

  it("restores the connected-AI-apps clause only in the Connector edition", () => {
    expect(commentsPanelHint(true)).toContain("Connected AI apps you allow can read them");
  });
});

describe("base edition renders no own-AI copy", () => {
  it("keeps the rendered CommentsPanel clean when connectorBuild is false", () => {
    const html = renderToStaticMarkup(
      createElement(CommentsPanel, { nodeId: 1, connectorBuild: false })
    );
    assertClean("CommentsPanel(base)", html);
  });

  it("still surfaces the AI-apps note in the Connector edition", () => {
    const html = renderToStaticMarkup(
      createElement(CommentsPanel, { nodeId: 1, connectorBuild: true })
    );
    expect(html).toContain("Connected AI apps");
  });
});

describe("the Local bundle check and this list stay in step", () => {
  it("forbids every own-AI marker in the Local bundle", () => {
    const script = readFileSync(new URL("../../../../scripts/check-frontend-edition.mjs", import.meta.url), "utf8") as string;
    const markers = script.slice(script.indexOf("const connectorMarkers = ["), script.indexOf("];", script.indexOf("const connectorMarkers = [")));
    for (const phrase of OWN_AI_BUNDLE_MARKERS) {
      expect(markers.includes(JSON.stringify(phrase)), `connectorMarkers is missing "${phrase}"`).toBe(true);
    }
  });
});

describe("Local edition text carries no own-AI words", () => {
  // Re-import the edition-gated modules with MODE set to the Local build's "offline", so the
  // Local variants are checked instead of the Connector ones vitest normally sees.
  async function inLocalMode<T>(load: () => Promise<T>): Promise<T> {
    vi.resetModules();
    vi.stubEnv("MODE", "offline");
    try {
      return await load();
    } finally {
      vi.unstubAllEnvs();
      vi.resetModules();
    }
  }

  it("keeps the Local guides, concept help, glossary and navigation clean", async () => {
    const local = await inLocalMode(async () => ({
      learning: await import("../views/LearningCenter"),
      help: await import("../BeginnerHelp"),
      settings: await import("../views/SettingsView"),
      nav: await import("../PrimaryNavigation")
    }));
    const guides = local.learning.visibleLearningTutorials(false)
      .map((tutorial) => [tutorial.title, tutorial.summary, ...tutorial.steps.map(local.learning.learningStepText)].join(" "))
      .join(" ");
    // The section map belongs to the Connector guides; Local names no AI settings section.
    const sections = (["connected-apps", "manual-tools", "provider"] as const)
      .map((section) => local.learning.learningDestinationName({ kind: "settings", view: "learning", section }))
      .join(" ");
    const help = Object.values(local.help.BEGINNER_HELP).map((entry) => [entry.title, ...entry.paragraphs].join(" ")).join(" ");
    const glossary = renderToStaticMarkup(createElement(local.settings.SettingsGlossaryCard));
    const nav = renderToStaticMarkup(createElement(local.nav.PrimaryNavButtons, {
      primaryView: "overview", onOverview: () => {}, onDiscover: () => {}, onRecovery: () => {}, onSettings: () => {}
    }));
    // Sanity: the Local variants really loaded (the Connector wording would say "never sent to AI").
    expect(guides).toContain("Search never reads a protected file's contents");
    expect(help).toContain("This version of Code Hangar has no AI features of its own.");
    assertClean("Local guides", guides);
    assertClean("Local guide destinations", sections);
    assertClean("Local concept help", help);
    assertClean("Local glossary", glossary);
    assertClean("Local navigation", nav);
  });

  it("gives the Local shell its own Settings help and protected-files summary", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain('const SETTINGS_NAV_HELP = connectorFrontendBuild ? "Appearance, help, project folders, protected files, AI and system." : LOCAL_SETTINGS_HELP;');
    expect(app).toContain('const PROTECTED_FILES_SUMMARY = `See which files keep their contents hidden: no preview, no search${connectorFrontendBuild ? ", never sent to AI" : ""}.`;');
    expect(app).not.toContain("no preview, no search, never sent to AI");
  });
});

describe("base edition build-capability copy is clean", () => {
  it("never names the app's own AI in the core-preview security summary", async () => {
    const status = await fixtureApi.securityStatus();
    // The fixture stands in for the base build: core only, no agent_automation.
    expect(status.activeFeatures).not.toContain("agent_automation");
    assertClean(
      "securityStatus",
      `${status.outboundNetwork} | ${status.mutationExecutor} | ${status.agentIpc} | ${status.notes.join(" | ")}`
    );
  });
});
