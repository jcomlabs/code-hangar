// @ts-expect-error Node is used only by the test runner.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css: string = readFileSync(new URL("../views/settings-readability.css", import.meta.url), "utf8");
const app: string = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
const main: string = readFileSync(new URL("../main.tsx", import.meta.url), "utf8");

describe("Settings readability (CSS contracts; browser geometry verified separately)", () => {
  it("loads in both editions and scopes the override to the Settings workspace", () => {
    expect(main).toContain('import "./views/settings-readability.css";');
    expect(app).toContain('primaryView === "settings" ? "workspace-settings" : ""');
    expect(css).toContain(".app-shell .workspace-settings > .right-pane");
    expect(css).not.toContain("--document-reading-size");
  });

  it("makes all four text choices monotonic and keeps explanations at least 12px", () => {
    const sizes = [
      /data-font-size="compact"\]\s*\{ --settings-text-size: (\d+)px;/,
      /\.app-shell\s*\{ --settings-text-size: (\d+)px;/,
      /data-font-size="large"\]\s*\{ --settings-text-size: (\d+)px;/,
      /data-font-size="xlarge"\]\s*\{ --settings-text-size: (\d+)px;/
    ].map(pattern => Number(css.match(pattern)?.[1]));
    expect(sizes).toEqual([12, 13, 15, 17]);
    expect(css).toContain("--settings-caption-size: max(12px, calc(var(--settings-text-size) - 1px))");
    for (const selector of ["small", ".settings-disclosure > summary strong", ".settings-guide-callout > div > span", ".learning-card-meta", ".learning-card-action"]) {
      expect(css).toContain(selector);
    }
    expect(css).not.toContain("!important");
  });

  it("uses panel width for compact Settings and preserves the disclosure indicator", () => {
    expect(css).toContain("container: settings / inline-size");
    expect(css).toContain("@container settings (max-width: 680px)");
    for (const grid of [".settings-maintenance-grid", ".settings-system-grid", ".settings-connector-flow", ".protection-state-grid", ".startup-preferences-grid"]) {
      expect(css).toContain(grid);
    }
    expect(css).toMatch(/summary::after\s*\{\s*flex-shrink: 0/);
  });

  it("provides an inset keyboard focus ring that disclosure overflow cannot clip", () => {
    expect(css).toMatch(/summary:focus-visible\s*\{\s*outline: 2px solid var\(--accent\);\s*outline-offset: -3px/);
  });

  it("lets a tall header scroll away when zoom leaves little vertical space", () => {
    expect(css).toMatch(/@media \(max-height: 560px\)\s*\{\s*\.app-shell \.workspace-settings \.tool-workspace-header\s*\{\s*position: static/);
  });

  it("gives definition labels a text-relative column without colliding with their values", () => {
    expect(css).toContain("grid-template-columns: minmax(7em, .35fr) minmax(0, 1fr)");
    expect(css).toMatch(/\.inspector-list\s*\{[^}]*column-gap: 16px/);
    expect(css).toMatch(/\.inspector-list :where\(dt, dd\)\s*\{\s*min-width: 0;\s*overflow-wrap: anywhere/);
  });
});
