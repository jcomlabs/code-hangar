import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8") as string;

const ui = read("../ui.tsx");
const settings = read("../views/SettingsView.tsx");
const css = read("../styles.css");

/** Every file that could plausibly render the pulse. */
const surfaces = [settings];

describe("the confirmation pulse is wired, and stays wired", () => {
  it("exists", () => {
    expect(ui).toContain("export function SuccessPulse(");
    expect(ui).toContain("export const SUCCESS_PULSE_MS");
  });

  it("is actually used by a surface", () => {
    // THIS IS THE POINT OF THIS FILE. The pulse was written in July as part of a
    // round called "dopamine micro-feedback", was never wired to anything, sat
    // unused for two months, and was then correctly deleted by a hygiene pass as
    // dead code. Deleting unused code was never the mistake; nobody noticing it
    // was unused is what cost it. If it goes unused again, this fails first and
    // says why, instead of it being quietly swept a second time.
    const used = surfaces.some((source) => /<SuccessPulse\b/.test(source));
    expect(
      used,
      "SuccessPulse is exported but no surface renders it. Either wire it to an " +
        "action whose result is invisible, or delete it deliberately and remove " +
        "this test — do not leave it exported and unused."
    ).toBe(true);
  });

  it("is used where the result is invisible, not where it is already on screen", () => {
    // The ladder is: in place > pulse > moment, and never two rungs for one
    // action. Startup preferences are the honest case — every other appearance
    // control changes the app as you touch it, so a pulse there would be the
    // second signal for something you can already see.
    expect(settings).toContain("const acknowledgeStartup =");
    const wired = settings.match(/acknowledgeStartup\("/g) ?? [];
    expect(wired.length).toBe(3);
  });

  it("clears itself, so no surface has to remember to", () => {
    expect(ui).toContain("setVisible(false)");
    expect(settings).toContain("onDone={() => setSavedStartup(null)}");
  });

  it("can be stopped by both the in-app toggle and the OS preference", () => {
    expect(ui).toContain("prefersReducedMotion(reduceMotion)");
    expect(css).toContain('.success-pulse[data-reduce-motion="true"]');
    expect(css).toContain("animation: none;");
  });

  it("is legible in the dark theme, not only the light one", () => {
    // This sheet keeps dark values in their own block near the end, so a rule
    // that defines only the light colour renders as a bright badge on black.
    expect(css).toContain('.app-shell[data-theme="oled"] .success-pulse {');
    expect(css).toContain('.app-shell[data-theme="oled"] .success-pulse-check {');
  });

  it("announces itself to a screen reader without stealing focus", () => {
    expect(ui).toContain('role="status"');
    expect(ui).toContain('aria-live="polite"');
  });
});
