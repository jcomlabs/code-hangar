// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// QA build g, window maximized on a 1360x768 screen: a long Delete dialog (links that stay, the
// first-time Second opinion card, the no-backup warning and its tick) grew past the window and its
// Cancel / "Delete 11 files permanently" row ended up under the Windows taskbar. The Delete rule
// allowed 100vh - 48px while the backdrop started the dialog 88px down. Every modal now takes its
// height limit from the same two margins its backdrop uses, scrolls its body, and pins its footer.

const read = (file: string) => readFileSync(new URL(`../${file}`, import.meta.url), "utf8") as string;
const styles = read("styles.css");
const deleteCss = read("views/delete-files.css");

/** Every declaration block whose selector list is exactly `selector`, comments stripped. */
function rulesFor(css: string, selector: string): string {
  const clean = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return [...clean.matchAll(new RegExp(`(?:^|\\n)\\s*${escaped}\\s*\\{([^}]*)\\}`, "g"))].map((match) => match[1]).join("\n");
}

function px(value: string): number {
  const match = /^(\d+)px$/.exec(value.trim());
  if (!match) throw new Error(`not a px value: ${value}`);
  return Number(match[1]);
}

const block = styles.slice(styles.indexOf("/* ==== modal safety"), styles.indexOf("/* ==== end modal safety ==== */"));

describe("every modal stays inside the window", () => {
  it("keeps the modal safety block last, so no later rule can undo it", () => {
    expect(block.length).toBeGreaterThan(0);
    const after = styles.slice(styles.indexOf("/* ==== end modal safety ==== */"));
    expect(after).not.toMatch(/max-height/);
  });

  it("bounds every dialog in a backdrop by the backdrop's own margins, in dvh with a vh fallback", () => {
    const backdrop = rulesFor(block, ".app-shell .dialog-backdrop");
    expect(backdrop).toContain("padding-top: var(--dialog-top);");
    expect(backdrop).toContain("padding-bottom: var(--dialog-bottom);");
    const dialog = rulesFor(block, '.app-shell .dialog-backdrop > [role="dialog"]');
    expect(dialog).toContain("max-height: calc(100vh - var(--dialog-top) - var(--dialog-bottom));");
    expect(dialog).toContain("max-height: calc(100dvh - var(--dialog-top) - var(--dialog-bottom));");
    // The vh line comes first, so engines that know dvh use it.
    expect(dialog.indexOf("100vh")).toBeLessThan(dialog.indexOf("100dvh"));
    expect(dialog).toContain("overflow-y: auto;");
    expect(dialog).toContain("overscroll-behavior: contain;");
  });

  it("leaves room above and below in every backdrop variant, and on short windows", () => {
    const variants = [
      ".app-shell .dialog-backdrop",
      ".app-shell .dialog-backdrop.recovery-backdrop",
      ".app-shell .dialog-backdrop.final-remove-backdrop",
      ".app-shell .dialog-backdrop.deep-scan-backdrop"
    ];
    for (const selector of variants) {
      const body = rulesFor(block, selector);
      const top = /--dialog-top:\s*([^;]+);/.exec(body);
      const bottom = /--dialog-bottom:\s*([^;]+);/.exec(body);
      expect(top, selector).not.toBeNull();
      expect(bottom, selector).not.toBeNull();
      expect(px(top![1])).toBeGreaterThanOrEqual(16);
      expect(px(bottom![1])).toBeGreaterThanOrEqual(16);
    }
    expect(block).toMatch(/@media \(max-height: 640px\) \{\s*\.app-shell \.dialog-backdrop \{\s*--dialog-top: 16px;\s*--dialog-bottom: 16px;/);
  });

  it("gives the Delete dialog no height of its own, so the shared limit applies", () => {
    const own = rulesFor(deleteCss, ".app-shell .delete-files-dialog");
    expect(own).not.toMatch(/max-height|overflow/);
  });

  it("bounds the Review changes, Compare, Turn on editing and Suggest a change dialogs too", () => {
    const modal = rulesFor(block, ".app-shell .modal-overlay > .modal");
    expect(modal).toContain("max-height: calc(100vh - 48px);");
    expect(modal).toContain("max-height: calc(100dvh - 48px);");
    expect(modal).toContain("overflow-y: auto;");
  });

  it("pins the Cancel / confirm row of each big dialog to the dialog's bottom edge", () => {
    const footers: Array<[string, string]> = [
      // Delete, Delete backup, Remove…, Start over
      [".app-shell .dialog-backdrop > .reset-all-dialog > .reset-all-actions", "bottom: -12px;"],
      // Confirm and Remove from list
      [".app-shell .dialog-backdrop > .confirm-action-dialog > .confirm-action-actions", "bottom: -8px;"],
      // Delete permanently (review and result)
      [".app-shell .dialog-backdrop > .final-remove-review-dialog .final-remove-dialog-actions", "bottom: -14px;"],
      // Viewer's Add to projects
      [".app-shell .dialog-backdrop > .viewer-add-dialog > .viewer-add-actions", "bottom: 0;"],
      // Unsaved changes
      [".app-shell .dialog-backdrop > .unsaved-drafts-dialog > .dialog-actions", "bottom: -20px;"],
      // Review changes, Compare, Turn on editing
      [".app-shell .modal-overlay > .modal > .change-review-actions", "bottom: 0;"],
      // Suggest a change
      [".app-shell .modal-overlay > .rewrite-dialog > .rewrite-actions", "bottom: -16px;"]
    ];
    for (const [selector, bottom] of footers) {
      const body = rulesFor(block, selector);
      expect(body, selector).toContain("position: sticky;");
      expect(body, selector).toContain(bottom);
      expect(body, selector).toContain("z-index: 1;");
    }
  });

  it("uses those classes in the dialogs themselves, as direct children where the rule says so", () => {
    const dialogs: Array<[string, RegExp]> = [
      ["views/DeleteFilesDialog.tsx", /className="dialog-backdrop" role="presentation" onMouseDown=\{\(\) => \{ if \(!running\) onClose\(null\); \}\}>\s*<div\s+ref=\{dialogRef\}\s+className="command-dialog reset-all-dialog delete-files-dialog"\s+role="dialog"/],
      ["views/DeleteBackupDialog.tsx", /className="command-dialog reset-all-dialog delete-backup-dialog"\s+role="dialog"/],
      ["views/RemoveProjectDialog.tsx", /className="command-dialog reset-all-dialog" role="dialog"/],
      ["views/StartOverDialog.tsx", /className="command-dialog reset-all-dialog start-over-dialog" role="dialog"/],
      ["views/AddProjectsDialog.tsx", /className="dialog-backdrop"[^>]*>\s*<div ref=\{dialogRef\} className="command-dialog add-projects-dialog" role="dialog"/],
      ["views/FinalRemoveReviewDialog.tsx", /className="dialog-backdrop final-remove-backdrop" role="presentation" onMouseDown=\{\(\) => \{ if \(canCancel\) onCancel\(\); \}\}>\s*<div\s+ref=\{dialogRef\}\s+className="command-dialog final-remove-review-dialog"\s+role="dialog"/]
    ];
    for (const [file, pattern] of dialogs) expect(read(file), file).toMatch(pattern);
    for (const file of ["views/DeleteFilesDialog.tsx", "views/DeleteBackupDialog.tsx", "views/RemoveProjectDialog.tsx", "views/StartOverDialog.tsx"]) {
      expect(read(file), file).toContain('<div className="reset-all-actions">');
    }
    expect(read("views/FinalRemoveReviewDialog.tsx")).toContain('<div className="confirm-action-actions final-remove-dialog-actions">');
  });
});
