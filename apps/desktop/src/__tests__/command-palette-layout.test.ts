import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

/**
 * The command palette shipped with every label ellipsised to ONE letter —
 * "Q…", "S…", "R…" — and no test saw it, because nothing here renders CSS.
 *
 * The cause is a coupling, not a typo: the palette dialog carries BOTH
 * `command-dialog` and `small`, and `.command-dialog.small button` lays out
 * `20px minmax(0, 1fr) auto` for dialogs whose rows start with an icon. A
 * command row has no icon, so the label landed in the 20px column. Each rule is
 * correct alone; they are only wrong together.
 *
 * This pins the three facts that have to stay true together. It cannot prove the
 * pixels — only the real app can, and that is where the bug was found — but it
 * fails the moment one side of the coupling moves without the other.
 */
const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
// The palette (CommandDialog) lives with the other on-demand dialogs.
const app = readFileSync(new URL("../views/AppDialogs.tsx", import.meta.url), "utf8") as string;

describe("the command palette's rows are laid out by the palette's own rule", () => {
  it("still has the coupling that caused the bug", () => {
    // 1. The palette dialog really does carry `small`.
    expect(app).toContain('className="command-dialog small" role="dialog" aria-modal="true" aria-label="Commands"');
    // 2. `.small` really does impose an icon-first grid on its buttons.
    expect(styles).toContain("grid-template-columns: 20px minmax(0, 1fr) auto;");
    // 3. A command row really does start with the label, not an icon.
    expect(app).toContain("<span>{command.label}</span>");
  });

  it("overrides that grid for command rows, with enough specificity to win", () => {
    expect(styles).toContain(".command-dialog.small .command-row {");
    expect(styles).toContain(".command-dialog.small .command-row > span {");

    // Three classes beats `.command-dialog.small button` (0,2,1) and
    // `.command-dialog.small button span` (0,2,2). Two would not.
    const selector = ".command-dialog.small .command-row";
    const block = styles.slice(styles.indexOf(`${selector} {`));
    const body = block.slice(0, block.indexOf("}"));
    expect(body, "the row must go back to flex").toContain("display: flex");
    expect(body, "and must drop the inherited template").toContain("grid-template-columns: none");
  });

  it("keeps the label able to take the room it needs", () => {
    const start = styles.indexOf(".command-dialog.small .command-row > span {");
    const body = styles.slice(start, styles.indexOf("}", start));
    expect(body).toContain("flex: 1 1 auto");
    expect(body).toContain("min-width: 0");
    // Ellipsis is right for a label that is genuinely too long; the bug was the
    // label having no width to be too long FOR.
    expect(body).toContain("text-overflow: ellipsis");
  });

  it("bounds the results grid column so the scrollbar never clips context pills", () => {
    const resultsStart = styles.indexOf(".command-results {");
    const resultsBody = styles.slice(resultsStart, styles.indexOf("}", resultsStart));
    expect(resultsBody).toContain("grid-template-columns: minmax(0, 1fr)");
    const groupStart = styles.indexOf(".command-results > div {");
    expect(groupStart).toBeGreaterThan(-1);
    const groupBody = styles.slice(groupStart, styles.indexOf("}", groupStart));
    expect(groupBody).toContain("min-width: 0");
    const pillStart = styles.lastIndexOf(".command-dialog .command-row > .command-context-pill {");
    const pillBody = styles.slice(pillStart, styles.indexOf("}", pillStart));
    expect(pillBody).toContain("overflow: hidden");
    expect(pillBody).toContain("text-overflow: ellipsis");
  });
});
