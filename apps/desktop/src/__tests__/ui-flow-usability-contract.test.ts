// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
// Settings › System lives in its own lazy-loaded module; the Settings pages are App plus it.
const systemSource = readFileSync(new URL("../views/SettingsSystemView.tsx", import.meta.url), "utf8") as string;
const settingsSource = `${appSource}\n${systemSource}`;

describe("UI-flow usability contracts", () => {
  it("keeps secondary sidebar detail out of the default reading path", () => {
    expect(appSource).toContain("const pathShown = showAllProjectPaths;");
    // Explorer (20 Nov 2026) hides the conversations list while it fills the sidebar.
    expect(appSource).toContain("(sessionInventory.length > 0 || advancedMode || realProjectCount > 0) ? <section");
    expect(appSource).toContain("{displayedRecentItems.length > 0 ? <section");
    expect(appSource).toContain("{advancedMode ? <div className=\"list-controls\" role=\"group\" aria-label=\"Sort and filter projects\">");
  });

  it("keeps Settings split into six named, task-oriented destinations", () => {
    const settingsNavStart = appSource.indexOf('<nav className="tool-subnav" aria-label="Settings sections">');
    const settingsNavEnd = appSource.indexOf("</nav>", settingsNavStart);
    const settingsNav = appSource.slice(settingsNavStart, settingsNavEnd);

    expect(settingsNavStart).toBeGreaterThanOrEqual(0);
    for (const label of ["Appearance &amp; startup", "Help & tutorials", "Project folders", "Protected files", "AI assistance", "System"]) {
      expect(settingsNav).toContain(label);
    }
    expect(settingsNav.match(/<button/g)).toHaveLength(6);
  });

  it("keeps technical and connector configuration collapsed until requested", () => {
    expect(systemSource).toContain("<strong>This version and Windows</strong>");
    expect(systemSource).toContain("<strong>Speed and PC use</strong>");
    expect(systemSource).toContain("<strong>Support file and word list</strong>");
    expect(appSource).toContain("<strong>Manage apps and permissions</strong>");
    expect(appSource).toContain("<strong>Set up Explain with AI</strong>");
    const disclosures = settingsSource.match(/<details\b[^>]*className="settings-disclosure(?: [^"]*)?"[^>]*>/g) ?? [];
    // 2 on System + 3 on AI assistance. The AI page lost one nesting level on purpose
    // (flow item A4: "Connected AI apps" now holds the connect steps directly), so the
    // floor is 5; every one of them must still start collapsed (next assertion).
    expect(disclosures.length).toBeGreaterThanOrEqual(5);
    expect(disclosures.every((tag) => !/\sopen(?:[\s=>])/.test(tag))).toBe(true);
    for (const section of ["connected-apps", "manual-tools", "provider"]) {
      expect(disclosures.some((tag) => tag.includes(`id="learning-${section}"`))).toBe(true);
    }
  });

  it("states the cleanup boundary at the AI configuration entry point", () => {
    const intro = appSource.slice(appSource.indexOf('className="settings-connector-intro"'), appSource.indexOf('<h3 id="general-ai-heading">'));
    const entries = [...intro.matchAll(/<li>(.*?)<\/li>/g)].map((match) => match[1]);
    expect(entries).toHaveLength(3);
    expect(entries[1]).toContain(">Second opinion</Term>");
    expect(entries[1]).toContain(">Jev</Term> or General AI");
    expect(entries[1]).toContain('section: "second-opinion"');
    expect(appSource).toContain("AI never cleans up on its own: every backup, move and delete waits for your confirmation in Review &amp; clean.");
    expect(entries[0]).toContain('section: "provider"');
    expect(entries[2]).toContain('section: "connected-apps"');
    const general = appSource.indexOf('<h3 id="general-ai-heading">General AI</h3>');
    const secondOpinion = appSource.indexOf("panelAnchorRef={learningSectionRefs.secondOpinion}");
    const apps = appSource.indexOf('<h3 id="connected-ai-apps-heading">Connected AI apps</h3>');
    expect(general).toBeGreaterThan(0);
    expect(secondOpinion).toBeGreaterThan(general);
    expect(apps).toBeGreaterThan(secondOpinion);
    expect(appSource.indexOf('id="learning-connected-apps"')).toBeGreaterThan(apps);
  });
});
