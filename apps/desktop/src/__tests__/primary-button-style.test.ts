// @ts-expect-error Node is used only by the test runner.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
const rules = [...css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)]
  .map((match) => ({ selector: match[1].trim().replace(/\s+/g, " "), body: match[2] }));
const rule = (selector: string) => rules.find((entry) => entry.selector === selector)?.body ?? "";
const hexValue = (body: string, property: string) => body.match(new RegExp(`(?:^|[;\\s])${property}:\\s*(#[\\da-f]{3,6});`, "i"))?.[1] ?? "";
function luminance(hex: string) {
  const digits = hex.slice(1);
  const full = digits.length === 3 ? [...digits].map((digit) => digit + digit).join("") : digits;
  return [0, 2, 4].map((offset) => {
    const value = Number.parseInt(full.slice(offset, offset + 2), 16) / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  }).reduce((sum, value, index) => sum + value * [0.2126, 0.7152, 0.0722][index], 0);
}
function contrast(foreground: string, background: string) {
  const [light, dark] = [luminance(foreground), luminance(background)].sort((a, b) => b - a);
  return (light + 0.05) / (dark + 0.05);
}

describe("primary actions reuse the established action-button system", () => {
  it("shares base dimensions, tokens and typography instead of falling back to browser button defaults", () => {
    const base = rule(".action-button, .primary-button");
    for (const declaration of ["min-height: 32px", "padding: 0 10px", "border: 1px solid var(--accent)", "border-radius: 7px", "background: var(--surface)", "color: var(--accent)", "font-size: calc(12px * var(--text-scale, 1))", "font-weight: 700", "cursor: pointer"]) expect(base).toContain(declaration);
    expect(base).not.toContain("!important");
    expect(rule(".primary-button:focus-visible:not(:disabled)")).toContain("outline: 2px solid var(--accent)");
    expect(rule(".primary-button:focus-visible:not(:disabled)")).toContain("outline-offset: 2px");
  });

  it("keeps disabled actions visibly unavailable and out of hover, press and focus-enabled styling", () => {
    const disabled = rule(".action-button:disabled, .primary-button:disabled");
    for (const declaration of ["border-color: var(--line)", "color: var(--muted)", "cursor: not-allowed", "opacity: 0.85"]) expect(disabled).toContain(declaration);
    const oled = rules.find((entry) => entry.selector.includes('data-theme="oled"') && entry.selector.includes(".primary-button:disabled"))?.body ?? "";
    for (const declaration of ["background: #111720", "color: #8fa0b3", "opacity: 1"]) expect(oled).toContain(declaration);
    const enabledStates = rules.filter((entry) => entry.selector.includes(".primary-button") && /:(?:hover|active|focus-visible)/.test(entry.selector) && !entry.body.includes("transform: none"));
    expect(enabledStates.length).toBeGreaterThanOrEqual(3);
    for (const state of enabledStates) expect(state.selector).toContain(":not(:disabled)");
  });

  it("shares transition and press feedback while respecting both reduced-motion controls", () => {
    const transition = rules.find((entry) => entry.selector.includes(".primary-button") && entry.body.includes("transition:"))?.body ?? "";
    for (const property of ["background-color", "border-color", "box-shadow", "transform"]) expect(transition).toContain(`${property} var(--motion-fast) var(--ease-out)`);
    expect(rule(":where(.toolbar-button, .segmented, .action-button, .primary-button, .secondary-button):not(:disabled):active")).toContain("transform: translateY(1px)");
    const reduced = rules.filter((entry) => entry.selector.includes(".primary-button") && entry.body.includes("transform: none !important"));
    expect(reduced).toHaveLength(2);
    expect(reduced.some((entry) => entry.selector.includes('data-reduce-motion="true"'))).toBe(true);
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\)[\s\S]*?\.primary-button,[\s\S]*?transform: none !important/);
  });

  it("retains readable enabled palettes and a visible focus accent in Light and OLED (source colors only)", () => {
    const light = rule(":root");
    expect(contrast(hexValue(light, "--accent"), hexValue(light, "--surface"))).toBeGreaterThanOrEqual(4.5);
    const oled = rule('.app-shell[data-theme="oled"] .action-button:not(:disabled), .app-shell[data-theme="oled"] .primary-button:not(:disabled)');
    expect(contrast(hexValue(oled, "color"), hexValue(oled, "background"))).toBeGreaterThanOrEqual(4.5);
    expect(contrast(hexValue(rule('.app-shell[data-theme="oled"]'), "--accent"), hexValue(oled, "background"))).toBeGreaterThanOrEqual(3);
    // Danger actions remain a separate visual class, not an alias of primary.
    expect(rules.filter((entry) => entry.selector.includes(".primary-button")).every((entry) => !entry.selector.includes(".danger-button") && !entry.selector.includes(".danger-outline"))).toBe(true);
    expect(rule('.app-shell[data-theme="oled"] .danger-outline:not(:disabled)')).toContain("color: #ffc4bd");
  });

  it("changes spacing only for the two named Connector sections", () => {
    expect(rule(".pane-section.compact.settings-connector-introduction").trim()).toBe("padding-bottom: 0;");
    expect(rule(".pane-section.compact.settings-connector-groups").trim()).toBe("padding-top: 14px;");
    expect(rule(".pane-section.compact").trim()).toBe("margin-bottom: 12px;");
  });
});
