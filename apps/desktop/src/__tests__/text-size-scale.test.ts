// @ts-expect-error Node is used only by the test runner.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Owner report of 27 Nov 2026: with Text size on "Extra large", What changed stayed tiny.
// The setting only reached text that inherits its size; some six hundred rules set their
// own size in px. Every fixed size now multiplies by --text-scale, and this keeps a new
// fixed size from bringing the defect back.

const read = (path: string): string => readFileSync(new URL(path, import.meta.url), "utf8");

/** The stylesheets of the main window. standalone.css is the separate editor window, outside .app-shell. */
const SCALED_SHEETS = [
  "../styles.css",
  "../views/ai-learning.css",
  "../views/delete-files.css",
  "../views/recap-ai.css",
  "../views/project-center/markdown-reader.css"
];

describe("Text size reaches every fixed size", () => {
  const styles = read("../styles.css");

  it("defines the scale per Text size choice, with Normal and Small unchanged", () => {
    expect(styles).toMatch(/\.app-shell \{\s*--text-scale: 1;\s*\}/);
    expect(styles).toMatch(/\.app-shell\[data-font-size="large"\] \{\s*--text-scale: 1\.15;\s*\}/);
    expect(styles).toMatch(/\.app-shell\[data-font-size="xlarge"\] \{\s*--text-scale: 1\.3;\s*\}/);
    expect(styles).not.toMatch(/data-font-size="compact"\] \{\s*--text-scale/);
  });

  it("keeps the inherited size in step with the scale (13px times 1.15 and 1.3)", () => {
    expect(styles).toMatch(/\.app-shell \{[^}]*font-size: 13px;/);
    expect(styles).toMatch(/\.app-shell\[data-font-size="compact"\] \{\s*font-size: 12px;/);
    expect(styles).toMatch(/\.app-shell\[data-font-size="large"\] \{\s*font-size: 15px;/);
    expect(styles).toMatch(/\.app-shell\[data-font-size="xlarge"\] \{\s*font-size: 17px;/);
  });

  it("leaves no fixed px size outside the four base rules", () => {
    for (const sheet of SCALED_SHEETS) {
      const css = read(sheet);
      const fixed = css.match(/font-size:\s*[\d.]+px/g) ?? [];
      // styles.css keeps exactly the four base sizes on .app-shell itself.
      expect(fixed, sheet).toHaveLength(sheet === "../styles.css" ? 4 : 0);
      expect(css.match(/font:\s*(?:\d+\s+)?[\d.]+px/g) ?? [], sheet).toHaveLength(0);
    }
    expect(styles.match(/font-size: calc\([\d.]+px \* var\(--text-scale, 1\)\)/g)?.length ?? 0).toBeGreaterThan(600);
  });

  it("What changed, where the owner saw it, scales its own text", () => {
    for (const selector of [".recap-metrics > span", ".recap-readonly-note"]) {
      const start = styles.indexOf(`${selector} {`);
      expect(start, selector).toBeGreaterThan(-1);
      const rule = styles.slice(start, styles.indexOf("}", start));
      expect(rule, selector).toContain("font-size: calc(");
      expect(rule, selector).toContain("var(--text-scale, 1)");
    }
    expect(read("../views/recap-ai.css")).toContain("var(--text-scale, 1)");
  });
});

// The top bar keeps its controls on one row by collapsing labels at fixed window widths.
// With larger text the same controls need more room: on a 1920 px window in Extra large
// the bar wrapped onto a second row, over the page, while a scan ran (28 Nov 2026).
describe("the top bar's breakpoints follow the text size", () => {
  const styles = read("../styles.css");
  const block = (query: string) => {
    const start = styles.indexOf(`${query} {`);
    expect(start, query).toBeGreaterThan(-1);
    let depth = 0;
    for (let index = styles.indexOf("{", start); index < styles.length; index += 1) {
      if (styles[index] === "{") depth += 1;
      else if (styles[index] === "}" && (depth -= 1) === 0) return styles.slice(start, index + 1);
    }
    throw new Error(query);
  };
  const SCALES = [["large", 1.15], ["xlarge", 1.3]] as const;

  it("repeats each breakpoint at its width times the scale, for that text size only", () => {
    for (const [size, scale] of SCALES) {
      const prefix = `:where(.app-shell[data-font-size="${size}"]) `;
      const labels = block(`@media (max-width: ${Math.ceil(1600 * scale)}px)`);
      expect(labels).toContain(`${prefix}.resource-meter,`);
      expect(labels).toContain(`${prefix}.topbar-actions .toolbar-button:has(kbd) .tb-label {`);
      const meter = block(`@media (max-width: ${Math.ceil(1240 * scale)}px)`);
      expect(meter).toContain(`${prefix}.resource-meter .resource-meter-sep,`);
      const icons = block(`@media (max-width: ${Math.ceil(1120 * scale)}px)`);
      expect(icons).toContain(`${prefix}.topbar-actions .toolbar-button .tb-label {`);
      const compact = block(`@media (min-width: 761px) and (max-width: ${Math.ceil(1020 * scale)}px)`);
      expect(compact).toContain(`${prefix}.topbar-actions {`);
      expect(compact).toContain("flex-wrap: nowrap;");
    }
  });

  it("every rule in the repeated blocks is scoped to its text size", () => {
    for (const [size, scale] of SCALES) {
      for (const width of [1600, 1240, 1120]) {
        const body = block(`@media (max-width: ${Math.ceil(width * scale)}px)`);
        const selectors = [...body.matchAll(/^ {2}([^\s@}][^{]*)\{/gm)].flatMap((match) => match[1].split(","));
        expect(selectors.length).toBeGreaterThan(0);
        for (const selector of selectors) {
          expect(selector.trim().startsWith(`:where(.app-shell[data-font-size="${size}"]) `), `${width}: ${selector}`).toBe(true);
        }
      }
    }
  });

  it("a repeated rule is exactly as strong as the rule it repeats", () => {
    // Written as `.app-shell[data-font-size] .brand span`, the repeated rule beat
    // `.brand-flyout button span { display: block }` and the Menu showed four icons with
    // no words at Large and Extra large (independent review, 28 Nov 2026).
    const start = styles.indexOf("/* Top bar breakpoints, repeated for larger text");
    const end = styles.indexOf("@media (max-width: 760px) {", styles.indexOf("/* The same two compact-desktop blocks, repeated for larger text"));
    expect(start).toBeGreaterThan(-1);
    expect(end).toBeGreaterThan(start);
    const repeated = styles.slice(start, end);
    expect(repeated.match(/:where\(\.app-shell\[data-font-size="(?:large|xlarge)"\]\) /g)?.length).toBe(52);
    expect(repeated).not.toMatch(/(?<!\()\.app-shell\[data-font-size=/);
    expect(styles).toContain(".brand-flyout button span {");
  });

  it("the original breakpoints are still there for Normal text", () => {
    for (const query of ["@media (max-width: 1600px)", "@media (max-width: 1240px)", "@media (max-width: 1120px)"]) {
      expect(block(query)).not.toContain("data-font-size");
    }
  });
});
