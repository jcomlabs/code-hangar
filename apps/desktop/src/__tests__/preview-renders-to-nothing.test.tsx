import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { rendersToNothing } from "../views/project-center/previewDisplay";
import { renderMarkdownSafe } from "../markdown";

/**
 * Found by rendering every Markdown file on a real machine: vcpkg's
 * `pull_request_template.md` is 3.6 KiB of HTML comments and nothing else. Both
 * renderers correctly show nothing — and the reader showed a blank pane with no
 * explanation, which reads as a broken app rather than as a hidden file.
 *
 * The first version of this decided on the SOURCE text and passed against
 * invented objects that carried it. In rendered mode the backend sends
 * `source: None` and only the HTML, so that version could never have fired in
 * the desktop build. The shape the backend really sends is what these assert.
 */
const RENDERED = { mode: "rendered" as const };

describe("a file whose content is all hidden syntax", () => {
  it("decides on what the backend actually sends in rendered mode", () => {
    // Rendered mode: bytes on disk, HTML, and NO source. That is the whole
    // input this has to work from.
    expect(rendersToNothing({ ...RENDERED, sizeBytes: 3624, renderedHtml: "" })).toBe(true);
    expect(rendersToNothing({ ...RENDERED, sizeBytes: 12, renderedHtml: "   " })).toBe(true);

    // An empty file is empty; there is nothing to explain.
    expect(rendersToNothing({ ...RENDERED, sizeBytes: 0, renderedHtml: "" })).toBe(false);
    // A file that rendered something is not this case.
    expect(rendersToNothing({ ...RENDERED, sizeBytes: 40, renderedHtml: "<h1>Title</h1>" })).toBe(false);
    // Source mode shows the bytes, so it never needs the explanation.
    expect(rendersToNothing({ mode: "source", sizeBytes: 40, renderedHtml: "" })).toBe(false);
    // A missing size must not produce the notice on a guess.
    expect(rendersToNothing({ ...RENDERED, sizeBytes: null, renderedHtml: "" })).toBe(false);
    expect(rendersToNothing({ ...RENDERED, renderedHtml: "" })).toBe(false);
  });

  it("matches what the renderer actually produces for those shapes", () => {
    for (const source of [
      "<!-- a note for whoever edits this file -->",
      "<!-- one -->\n\n<!-- two -->\n",
      "[guide]: docs/guide.md\n[other]: docs/other.md\n"
    ]) {
      const renderedHtml = renderMarkdownSafe(source).html;
      expect(
        rendersToNothing({ ...RENDERED, sizeBytes: source.length, renderedHtml }),
        source
      ).toBe(true);
    }
    // And the near-miss: front matter alone still renders its metadata block.
    const frontMatterOnly = renderMarkdownSafe("---\nname: x\n---\n").html;
    expect(rendersToNothing({ ...RENDERED, sizeBytes: 20, renderedHtml: frontMatterOnly })).toBe(false);
  });

  it("is explained to the reader instead of leaving the pane blank", () => {
    const source = readFileSync(new URL("../views/project-center/PreviewPane.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain("if (rendersToNothing(preview)) {");
    expect(source).toContain("Nothing in this file is shown when rendered.");
    expect(source).toContain("Open Source to read it.");
  });

  it("reads a field the backend fills in rendered mode, not one it leaves empty", () => {
    // The bug this replaces in one assertion: `source` is None on this path.
    const db = readFileSync(new URL("../../../../crates/hangar-db/src/lib.rs", import.meta.url), "utf8") as string;
    const renderedArm = db.slice(db.indexOf("PreviewMode::Rendered if record.is_markdown"));
    // From this arm up to the NEXT one; searching from 1 so the arm's own
    // opening does not end the slice before it begins.
    const body = renderedArm.slice(0, renderedArm.indexOf("PreviewMode::", 1));
    expect(body, "the rendered arm must still send no source").toContain("source: None");
    expect(body, "and must still send the size the notice depends on").toContain("size_bytes");
  });
});
