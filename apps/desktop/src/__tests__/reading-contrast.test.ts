// @ts-expect-error Node is used only by the test runner.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { renderMarkdownSafe } from "../markdown";

const css = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
const rules = [...css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)]
  .map((match) => ({ selector: match[1].trim().replace(/\s+/g, " "), body: match[2] }));
const rule = (selector: string) => rules.find((entry) => entry.selector === selector)?.body ?? "";
type Rgb = [number, number, number];
function rgb(hex: string): Rgb {
  const digits = hex.slice(1);
  const full = digits.length === 3 ? [...digits].map((part) => part + part).join("") : digits;
  return [0, 2, 4].map((index) => Number.parseInt(full.slice(index, index + 2), 16)) as Rgb;
}
function mix(foreground: Rgb, background: Rgb, alpha: number): Rgb {
  return foreground.map((value, index) => value * alpha + background[index] * (1 - alpha)) as Rgb;
}
function luminance(color: Rgb) {
  return color.map((value) => {
    const normalized = value / 255;
    return normalized <= 0.04045 ? normalized / 12.92 : ((normalized + 0.055) / 1.055) ** 2.4;
  }).reduce((sum, value, index) => sum + value * [0.2126, 0.7152, 0.0722][index], 0);
}
function contrast(a: Rgb, b: Rgb) {
  const [light, dark] = [luminance(a), luminance(b)].sort((left, right) => right - left);
  return (light + 0.05) / (dark + 0.05);
}

describe("small reading text contrast (source palette, not whole-app certification)", () => {
  it("uses the theme error palette for text-edit review failures", () => {
    expect(rule(".edit-review-error")).toContain("color: var(--error-text)");
    for (const [selector, backgrounds] of [
      [":root", ["#eef2f6", "#fbfcfe", "#f5f7fa"]],
      ['.app-shell[data-theme="oled"]', ["#000000", "#050608", "#101722"]]
    ] as const) {
      const color = rule(selector).match(/--error-text:\s*(#[\da-f]{6})/)?.[1];
      expect(color).toBeDefined();
      for (const background of backgrounds) expect(contrast(rgb(color!), rgb(background))).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("does not carry light-theme cleanup heading and warning colors into OLED", () => {
    const prefix = '.app-shell[data-theme="oled"] ';
    expect(rule(`${prefix}.final-cleanup-heading h2`)).toContain("color: var(--text)");
    const oled = rule('.app-shell[data-theme="oled"]');
    const text = oled.match(/--text:\s*(#[\da-f]{6})/)?.[1];
    expect(text).toBeDefined();
    expect(contrast(rgb(text!), rgb("#160f05"))).toBeGreaterThanOrEqual(4.5);
    for (const [selector, color] of [
      [".final-cleanup-eyebrow", "#ffd497"],
      [".final-cleanup-summary .needs svg", "#ffd497"],
      [".final-cleanup-summary .blocked svg", "#ffd497"],
      [".final-cleanup-summary .ready svg", "#57d5ba"],
      [".final-cleanup-expiry.is-expired", "#ffb0b0"]
    ]) {
      expect(rules.find((entry) => entry.selector.split(", ").includes(prefix + selector))?.body).toContain(`color: ${color}`);
      for (const background of ["#160f05", "#000000", "#050505"]) {
        expect(contrast(rgb(color), rgb(background)), selector).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("keeps the focused Deep Scan copy and badge readable across the gradient", () => {
    const rule = css.match(/\.deep-scan-cta:hover,\s*\.deep-scan-cta:focus-visible\s*\{([^}]+)\}/)?.[1] ?? "";
    const colors = [...rule.matchAll(/#[\da-f]{6}/gi)].map((match) => rgb(match[0]));
    expect(colors).toHaveLength(2);
    expect(css).toMatch(/\.deep-scan-cta-text span\s*\{[^}]*color: #fff;/);
    expect(css).toMatch(/\.deep-scan-cta-action\s*\{[^}]*background: rgb\(255 255 255 \/ 10%\)/);
    for (let step = 0; step <= 20; step += 1) {
      const background = mix(colors[0], colors[1], step / 20);
      for (const foreground of [rgb("#fff"), rgb("#eef3fb")]) {
        expect(contrast(foreground, background)).toBeGreaterThanOrEqual(4.5);
      }
      expect(contrast(rgb("#fff"), mix(rgb("#fff"), background, 0.1))).toBeGreaterThanOrEqual(4.5);
    }
    expect(css).toMatch(/\.deep-scan-cta:focus-visible\s*\{[^}]*outline: 2px solid var\(--accent\)/);
  });

  it("keeps syntax text readable on the light source surface", () => {
    const root = css.match(/:root\s*\{([^}]+)\}/)?.[1] ?? "";
    const colors = [...root.matchAll(/--syntax-([\w-]+): (#[\da-f]{6});/gi)];
    expect(colors).toHaveLength(6);
    for (const [, token, color] of colors) {
      expect(contrast(rgb(color), rgb("#f8fbff")), token).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("makes local Markdown links identifiable without relying on their color", () => {
    const link = rule(".markdown-preview a");
    expect(link).toContain("text-decoration-line: underline");
    expect(link).toContain("text-decoration-thickness: 0.075em");
    expect(link).toContain("text-underline-offset: 0.15em");
    expect(link).not.toContain("text-decoration: none");
    // Existing local navigation remains an anchor; blocked/remote content must
    // not be made clickable to gain the new presentation.
    const rendered = renderMarkdownSafe("Read the [guide](docs/guide.md) or [remote page](https://example.invalid).");
    expect(rendered.html).toContain('data-local-path="docs/guide.md"');
    expect(rendered.html).toContain('class="preview-remote-link"');
    expect(rendered.html).not.toContain('href="https://');
  });

  it("gives Markdown links visible keyboard focus and stationary hover feedback", () => {
    const hover = rule(".markdown-preview a:hover");
    expect(hover).toContain("text-decoration-thickness: 0.14em");
    expect(hover).not.toMatch(/transform|translate|scale/);
    const focus = rule(".markdown-preview a:focus-visible");
    expect(focus).toContain("outline: 2px solid var(--accent)");
    expect(focus).toContain("outline-offset: 3px");
    expect(focus).not.toContain("outline: none");
    // Both theme override groups continue to change colors only: they cannot
    // silently remove the shared underline/focus affordance.
    const overrides = rules.filter((entry) => entry.selector.includes('data-theme="oled"') && entry.selector.includes(".markdown-preview a"));
    expect(overrides.length).toBeGreaterThan(0);
    for (const override of overrides) expect(override.body).not.toMatch(/text-decoration|outline/);
  });
});
