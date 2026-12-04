// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8");
const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");

describe("responsive shell layout", () => {
  it("keeps the optional banner, workspace and status rows aligned at narrow widths", () => {
    expect(styles).toMatch(
      /@media \(max-width: 760px\) \{\s*\.app-shell \{\s*grid-template-rows: auto auto minmax\(0, 1fr\) minmax\(32px, auto\);/
    );
  });

  it("does not float the expanded-sidebar collapse control over navigation rows", () => {
    expect(styles).toMatch(
      /\.left-pane:not\(\.pane-collapsed\) > \.pane-collapse-button\.left \{\s*position: relative;\s*top: auto;/
    );
  });

  it("stacks tool filters from the content pane width before select labels clip", () => {
    expect(styles).toMatch(/\.workspace-tool \.right-pane \{\s*container: toolpane \/ inline-size;/);
    expect(styles).toMatch(
      /@container toolpane \(max-width: 620px\) \{\s*\.workspace-tool \.filter-grid \{\s*grid-template-columns: minmax\(0, 1fr\);/
    );
  });

  it("keeps the project-search description present for assistive technology", () => {
    const searchStart = appSource.indexOf('placeholder="Filter projects…"');
    const searchBlock = appSource.slice(searchStart, searchStart + 1300);

    expect(searchStart).toBeGreaterThanOrEqual(0);
    expect(searchBlock).toContain('aria-describedby="project-search-scope"');
    expect(searchBlock).toContain('id="project-search-scope"');
    expect(searchBlock).toContain(': "visually-hidden"');
    expect(styles).toMatch(/\.visually-hidden\s*\{[\s\S]*?clip: rect\(0, 0, 0, 0\)/);
  });

  it("has explicit compact, tablet and desktop layout thresholds", () => {
    expect(styles).toContain("@media (max-width: 760px)");
    expect(styles).toContain("@media (min-width: 761px) and (max-width: 1020px)");
    expect(styles).toContain("@media (max-width: 1080px)");
    expect(styles).toMatch(/@media \(max-width: 1080px\)[\s\S]*?body\s*\{\s*min-width: 0;/);
  });

  it("keeps standard and high-contrast muted text tokens distinct in both themes", () => {
    expect(styles).toMatch(/:root\s*\{[\s\S]*?--muted: #596579;/);
    expect(styles).toMatch(/\.app-shell\[data-contrast="high"\]\s*\{[\s\S]*?--muted: #445064;/);
    expect(styles).toMatch(/\.app-shell\[data-theme="oled"\]\[data-contrast="high"\]\s*\{[\s\S]*?--muted: #d5deea;/);
  });
});
