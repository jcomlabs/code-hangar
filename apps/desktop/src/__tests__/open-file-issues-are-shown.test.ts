import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

/**
 * "Open file connections" printed "<n> need review" and then drew only the
 * resolved links. The number was true — a README linking to a `docs/diagram.png`
 * that is not on disk produces exactly one — but nothing on the screen said
 * which link it was, and the "References needing review" section further up is a
 * different set that does not include it.
 *
 * So the app reported a problem about the file you were reading and gave you no
 * way to find it. Same shape as the review dead-end fixed earlier on this
 * branch: a count is not a finding until you can reach the thing it counts.
 *
 * Rendered as themed text rather than as rows in `.connection-list`, whose
 * styling applies to `button` children only — a `div` there would have looked
 * broken, and the OLED theme block would have missed it entirely.
 */
const view = readFileSync(new URL("../views/ProjectHomeViews.tsx", import.meta.url), "utf8") as string;
// The section is headed "Links in the open file" (it was "Open file connections"); the hint for
// when no file is open moved to the top of the tab, so the end marker is a comment.
const sectionStart = view.indexOf("Links in the open file");
const sectionEnd = view.indexOf("end of the open file's links");
const section = view.slice(sectionStart, sectionEnd);

describe("the open file's own broken links are visible", () => {
  it("draws the issues it counts", () => {
    expect(sectionStart, "the open-file section heading is missing").toBeGreaterThanOrEqual(0);
    expect(sectionEnd, "the open-file section end marker is missing").toBeGreaterThan(sectionStart);
    expect(section, "the count is still printed").toContain("{issues.length} broken or unclear");
    expect(section, "counting without drawing is the dead end this fixes").toContain("issues.map(");
    expect(section).toContain("graphIssueLabel(issue.kind)");
    expect(section, "the link target is what identifies it").toContain("issue.target");
  });

  it("stays out of the connection list, which only styles buttons", () => {
    const rendered = section.slice(section.indexOf("issues.map("));
    expect(rendered, "a div inside .connection-list is unstyled and unthemed").not.toContain(
      "connection-list"
    );
    expect(rendered).toContain("project-home-note");
  });

  it("says what a markdown link problem actually is", () => {
    // The generic fallback, "Reference needs review", does not distinguish a
    // target that is absent from a name that matches two files.
    expect(view).toContain('kind === "unresolved_markdown_link"');
    expect(view).toContain('kind === "ambiguous_markdown_link"');
    expect(view).toContain("Link points at a file that is not there");
    expect(view).toContain("Link matches more than one file");
    // And the help text has to say it is not damage: an outside link is normal.
    expect(view).toContain("Nothing here is broken by it");
  });
});
