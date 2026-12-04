import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

/**
 * Task items shipped with a bullet AND a checkbox on every line, in the reader
 * that matters most — the one that renders project files.
 *
 * The cause is that this app has TWO markdown renderers and they label the same
 * construct differently. `markdown.ts` writes `<li class="task-list-item">`;
 * pulldown-cmark, which renders every project file, writes a bare `<li>` with
 * the checkbox as its first child and no class at all. The stylesheet keyed on
 * the class, so it styled the smaller surface and silently did nothing on the
 * larger one — green tests, dead CSS.
 *
 * `crates/hangar-preview` pins the native shape from its own side
 * (`a_task_item_puts_its_box_where_the_stylesheet_can_find_it`). This pins that
 * the stylesheet still covers BOTH shapes. Neither test can prove the pixels —
 * only the running app showed the double marker — but together they fail as
 * soon as one renderer's output and the stylesheet drift apart.
 */
const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
const tsRenderer = readFileSync(new URL("../markdown.ts", import.meta.url), "utf8") as string;

function ruleBody(selector: string): string {
  const start = styles.indexOf(`${selector} {`);
  expect(start, `missing rule for ${selector}`).toBeGreaterThan(-1);
  return styles.slice(start, styles.indexOf("}", start));
}

describe("a task item is styled whichever renderer wrote it", () => {
  it("still has the divergence that caused the bug", () => {
    // The TS renderer labels the item...
    expect(tsRenderer).toContain('<li class="task-list-item">');
    // ...and the native one is the reason a second rule is needed. Its shape is
    // asserted in Rust; here we only record that the class is NOT universal, so
    // nobody deletes the shape-based rule believing it to be a duplicate.
    expect(
      styles.includes('.markdown-preview li:has(> input[type="checkbox"])'),
      "the shape-based rule is what reaches the project-file reader",
    ).toBe(true);
  });

  it("hides the bullet on both shapes, so no item shows a dot and a box", () => {
    for (const selector of [
      ".markdown-preview .task-list-item",
      '.markdown-preview li:has(> input[type="checkbox"])',
    ]) {
      expect(ruleBody(selector), selector).toContain("list-style: none");
    }
  });

  it("sizes the box on both shapes", () => {
    for (const selector of [
      '.markdown-preview .task-list-item input[type="checkbox"]',
      '.markdown-preview li > input[type="checkbox"]',
    ]) {
      const body = ruleBody(selector);
      expect(body, selector).toContain("width: 13px");
      expect(body, selector).toContain("accent-color: var(--accent)");
    }
  });

  it("reaches every surface that mounts rendered markdown", () => {
    // Both rules are scoped to `.markdown-preview`. That is only enough while
    // all three surfaces still mount inside it — the project-file reader (the
    // native renderer) plus the two TypeScript ones. Rename the container on any
    // of them and the styling silently stops applying there, which is the exact
    // failure this file exists to prevent.
    const preview = readFileSync(new URL("../views/project-center/PreviewPane.tsx", import.meta.url), "utf8") as string;
    const aiMarkdown = readFileSync(new URL("../views/AiMarkdown.tsx", import.meta.url), "utf8") as string;
    const sessionTurn = readFileSync(new URL("../views/SessionTurnBody.tsx", import.meta.url), "utf8") as string;

    expect(preview, "project files").toContain('className="markdown-preview"');
    expect(aiMarkdown, "AI answers").toContain('["markdown-preview", className]');
    expect(sessionTurn, "session transcripts").toContain('className="session-turn-body markdown-preview session-turn-markdown"');
  });

  it("keeps the :has() rule out of the class rule's selector list", () => {
    // A browser that does not understand `:has()` discards the WHOLE selector
    // list it appears in. Grouping them would take the class-based styling down
    // with it; separate rules mean the addition can fail alone.
    const grouped = /\.task-list-item[^{]*:has\(|\:has\([^)]*\)[^{]*\.task-list-item/;
    expect(grouped.test(styles), "the two rules must stay separate").toBe(false);
  });
});
