// @ts-expect-error Node is used only by the test runner.
import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const DIRS = ["../", "../views/", "../views/project-center/", "../standalone/"];

/** Every .tsx source file as [name, text]. */
function sourceFiles(): Array<[string, string]> {
  const out: Array<[string, string]> = [];
  for (const dir of DIRS) {
    const url = new URL(dir, import.meta.url);
    for (const name of readdirSync(url) as string[]) {
      if (name.endsWith(".tsx")) out.push([name, readFileSync(new URL(name, url), "utf8") as string]);
    }
  }
  return out;
}

describe("modal dialogs own the keyboard", () => {
  // These keep their own focus code (written before the shared trap, or a find bar that
  // is modal only to itself). Each must be blocked by name where shortcuts are handled.
  const OWN_FOCUS_CODE = new Set([
    "DecisionProviderReview.tsx",
    "FinalRemoveReviewDialog.tsx",
    "ReaderFind.tsx",
    "ShellOpenModeDialog.tsx"
  ]);

  it("every aria-modal dialog uses the shared focus trap, or is on the short list that has its own", () => {
    const missing: string[] = [];
    const files = sourceFiles();
    // The scan really reads the dialogs it is meant to guard.
    expect(files.map(([name]) => name)).toContain("RecoveryRequiredDialog.tsx");
    for (const [name, text] of files) {
      if (!text.includes('aria-modal="true"')) continue;
      if (text.includes("useDialogFocusTrap") || OWN_FOCUS_CODE.has(name)) continue;
      missing.push(name);
    }
    // A dialog with no trap leaves focus on the page behind it: Tab walks the hidden
    // sidebar, and a screen reader is told "modal" while focus is outside.
    expect(missing).toEqual([]);
  });

  it("Ctrl+K, Ctrl+P and Alt+arrows are off while Delete permanently or the open-from-Windows choice is open", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    // Neither dialog registers with the shared trap, so the palette would open underneath
    // and take the keyboard: Enter could run a command behind a permanent-delete review.
    expect(app).toContain("finalRemove: finalRemoveReview !== null");
    expect(app).toContain("shellOpen: shellOpenChoice !== null");
  });
});

describe("OLED keeps focus and hover visible", () => {
  const css = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;

  it("gives a focus ring back to the controls whose own focus rule only changed border and background", () => {
    // Their base rules set outline: 0 and the OLED base rule resets border and background,
    // so without this nothing showed where the keyboard focus was.
    for (const control of [".tool-back-button", ".pane-collapse-button", ".project-list-more", ".root-list-more", ".project-context-grid button", ".connection-list button"]) {
      const rule = css.slice(css.lastIndexOf('.app-shell[data-theme="oled"] :is(.tool-back-button'));
      expect(rule.slice(0, rule.indexOf("}")), control).toContain(control);
    }
    expect(css).toMatch(/\.app-shell\[data-theme="oled"\] :is\(\.tool-back-button[^{]*\):focus-visible \{\s*outline: 2px solid var\(--accent\);/);
  });

  it("gives rows a hover background, and never over a selected row", () => {
    expect(css).toMatch(/\.app-shell\[data-theme="oled"\] :is\(\.project-row[^{]*\.tree-row[^{]*\):hover:not\(\.selected, \.active\) \{\s*background: #141414;/);
  });

  it("styles the crash screen's reload question, which renders outside the app shell", () => {
    const boundary = readFileSync(new URL("../ErrorBoundary.tsx", import.meta.url), "utf8") as string;
    expect(boundary).toContain('className="app-crash-dialog"');
    expect(boundary).toContain('className="app-crash-dialog-actions"');
    expect(css).toMatch(/\n\.app-crash-dialog \{[^}]*background: var\(--surface, #fff\);/);
    expect(css).toMatch(/\n\.app-crash-dialog-actions \{/);
    // No stylesheet ever defined a bare .dialog class.
    expect(boundary).not.toContain('className="dialog"');
  });
});
