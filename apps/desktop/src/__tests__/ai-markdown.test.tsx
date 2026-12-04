import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AiMarkdown } from "../views/AiMarkdown";

describe("AI response Markdown", () => {
  it("renders common model formatting through the safe local renderer", () => {
    const html = renderToStaticMarkup(createElement(AiMarkdown, {
      text: "## Result\n\nThis is **clear**.\n\n- one\n- two\n\n<script>alert('no')</script>"
    }));

    expect(html).toContain("<h2>Result</h2>");
    expect(html).toContain("<strong>clear</strong>");
    expect(html).toContain("<ul>");
    expect(html).not.toContain("**clear**");
    expect(html).not.toContain("<script>");
  });

  /**
   * This is where a model's answer actually lands, and it is the third surface
   * mounting this renderer with dangerouslySetInnerHTML. The test above covered
   * a heading, bold and a flat list; an answer contains a great deal more than
   * that, and every construct below was wrong in this renderer at some point.
   */
  it("renders what a model's answer actually contains", () => {
    const answer = [
      "Two things to change, and one to check.",
      "",
      "### What to change",
      "",
      "1. Update `markdown.ts`",
      "   - the nested case is the one that mattered",
      "2. Re-run the gate",
      "",
      // Prose between, because a blank line alone does NOT end a list: `1, 2,
      // (blank), 7` is one list in CommonMark and renumbers to 3, which is what
      // native does too. A list that is genuinely separate keeps its numbering.
      "Then, picking up the numbering from the document it came from:",
      "",
      "7. And a step the author numbered themselves",
      "",
      "- [x] already done",
      "- [ ] not yet",
      "",
      "---",
      "",
      "> Careful: this one writes to disk.",
      "",
      "```rust",
      "let rendered = render_markdown_safe(source);",
      "```",
      "",
      "Run it with --offline, not \\*offline\\*.",
      "",
      "| file | state |",
      "| :--- | ---: |",
      "| markdown.ts | changed |",
      "",
      "Details in [the plan](docs/plan.md) and at <https://example.invalid/x>."
    ].join("\n");
    const html = renderToStaticMarkup(createElement(AiMarkdown, { text: answer }));

    expect(html, "ordered list").toContain("<ol>");
    expect(html, "nesting inside a numbered step").toMatch(/<ol>.*<ul>/s);
    expect(html, "the author's own numbering").toContain('start="7"');
    expect(html, "a done task").toContain('<input type="checkbox" disabled checked />');
    expect(html, "an open task").toContain('<input type="checkbox" disabled />');
    expect(html, "a rule").toContain("<hr />");
    expect(html, "a quote").toContain("<blockquote>");
    expect(html, "a fenced block with its language").toContain('<pre><code class="language-rust">');
    expect(html, "an aligned table").toContain('<td style="text-align: right">changed</td>');
    expect(html, "an escape").toContain("*offline*");
    expect(html, "a flag in prose").toContain("--offline");

    // An answer is read, not navigated: nothing in it is clickable, and a remote
    // address is shown without becoming a way to reach it.
    expect(html, "no anchor").not.toContain("<a ");
    expect(html).toContain('<span class="preview-local-link-inert">the plan</span>');
    expect(html, "remote stays inert").toContain("preview-remote-link");

    // And no source marker survives to be read as text.
    for (const marker of ["- [ ]", "- [x]", "```", "| file |", "\\*"]) {
      expect(html, `leaked marker ${marker}`).not.toContain(marker);
    }
  });

  it("cannot be made to carry markup by an answer, however it is shaped", () => {
    for (const payload of [
      "<img src=x onerror=alert(1)>",
      "- [ ] <script>alert(1)</script>",
      "> <iframe src=\"https://example.invalid\"></iframe>",
      "[click](javascript:alert(1))",
      "---\nname: <script>alert(1)</script>\n---\n\nbody"
    ]) {
      const html = renderToStaticMarkup(createElement(AiMarkdown, { text: payload }));
      expect(html, payload).not.toMatch(/<\s*(script|img|iframe|svg|object|embed)\b/i);
      expect(html, payload).not.toContain("<a ");
      for (const tag of html.match(/<[a-zA-Z][^>]*>/g) ?? []) {
        const skeleton = tag.replace(/"[^"]*"/g, '""');
        expect(skeleton, payload).not.toMatch(/\son[a-z]+\s*=/i);
      }
    }
  });
});
