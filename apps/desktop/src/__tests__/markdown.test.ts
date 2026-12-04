import { describe, expect, it } from "vitest";
import { markdownToPlainText, renderMarkdownSafe } from "../markdown";

describe("safe markdown preview", () => {
  it("escapes script tags instead of executing or rendering them", () => {
    const rendered = renderMarkdownSafe("# Hello\n<script>alert('x')</script>");

    expect(rendered.html).not.toContain("<script>");
    expect(rendered.html).toContain("&lt;script&gt;");
  });

  it("blocks remote images", () => {
    const rendered = renderMarkdownSafe("![remote](https://example.invalid/a.png)");

    expect(rendered.html).toContain("Remote image blocked");
    expect(rendered.html).not.toContain("<img");
    expect(rendered.html).not.toContain("https://example.invalid/a.png");
  });

  it("keeps remote links inert", () => {
    const rendered = renderMarkdownSafe("[remote](https://example.invalid)");

    expect(rendered.html).toContain("preview-remote-link");
    expect(rendered.html).not.toContain("href=\"https://example.invalid\"");
  });

  it("can render local links as honest non-interactive transcript text", () => {
    const rendered = renderMarkdownSafe("See [the plan](docs/plan.md).", { localLinks: "inert" });

    expect(rendered.html).toContain('<span class="preview-local-link-inert">the plan</span>');
    expect(rendered.html).not.toContain("<a ");
    expect(rendered.links).toEqual([{ label: "the plan", target: "docs/plan.md", isRemote: false }]);
  });

  it("keeps local links interactive by default for file previews", () => {
    const rendered = renderMarkdownSafe("See [the plan](docs/plan.md).");

    expect(rendered.html).toContain('data-local-path="docs/plan.md"');
  });

  it("renders bold inline text without exposing literal markdown markers", () => {
    const rendered = renderMarkdownSafe("This is **important** and __safe__.");

    expect(rendered.html).toContain("<strong>important</strong>");
    expect(rendered.html).toContain("<strong>safe</strong>");
    expect(rendered.html).not.toContain("**important**");
  });

  it("renders inline code and strikethrough without source markers", () => {
    const rendered = renderMarkdownSafe("Use `npm test`; ~~skip this~~.");

    expect(rendered.html).toContain("<code>npm test</code>");
    expect(rendered.html).toContain("<del>skip this</del>");
    expect(rendered.html).not.toContain("`npm test`");
    expect(rendered.html).not.toContain("~~skip this~~");
  });

  it("groups consecutive list items into semantic unordered and ordered lists", () => {
    const rendered = renderMarkdownSafe("- one\n- **two**\n\n1. first\n2. second");

    expect(rendered.html).toContain("<ul><li>one</li><li><strong>two</strong></li></ul>");
    expect(rendered.html).toContain("<ol><li>first</li><li>second</li></ol>");
    expect(rendered.html.match(/<ul>/g)).toHaveLength(1);
    expect(rendered.html.match(/<ol>/g)).toHaveLength(1);
  });

  it("renders simple blockquotes without the source prefix", () => {
    const rendered = renderMarkdownSafe("> Local only.");

    expect(rendered.html).toBe("<blockquote><p>Local only.</p></blockquote>");
  });

  it("renders simple pipe tables as safe HTML tables", () => {
    const rendered = renderMarkdownSafe("| Name | Status |\n| --- | --- |\n| README | **clean** |");

    expect(rendered.html).toContain("<table>");
    expect(rendered.html).toContain("<th>Name</th>");
    expect(rendered.html).toContain("<td><strong>clean</strong></td>");
    expect(rendered.html).not.toContain("| Name | Status |");
  });

  it("produces clean plain text for compact search snippets", () => {
    expect(markdownToPlainText("# Packaging\n\nShips as **two editions** with `local` files.")).toBe(
      "Packaging Ships as two editions with local files."
    );
    expect(markdownToPlainText("| Name | Status |\n| --- | --- |\n| README | **clean** |")).toBe(
      "Name Status README clean"
    );
  });
});

// Single-marker emphasis. Every case below is one this parser got WRONG at some
// point: the first version closed across code spans, the second mangled `*a*b*c*`
// into one run, and the content check made the whole reader cubic. They are kept
// as the specification because prose in this app's own docs hits all of them.
describe("single-marker emphasis", () => {
  it("renders it at all, which is the bug this fixes", () => {
    const rendered = renderMarkdownSafe("Read the *plan* and the _notes_ first.");

    expect(rendered.html).toContain("<em>plan</em>");
    expect(rendered.html).toContain("<em>notes</em>");
    expect(rendered.html).not.toContain("*plan*");
  });

  it("never closes inside a code span", () => {
    const rendered = renderMarkdownSafe("Call a*b then `c*d` and stop.");

    expect(rendered.html).toContain("<code>c*d</code>");
    expect(rendered.html).not.toContain("<em>");
  });

  it("still emphasises a phrase that CONTAINS inline code", () => {
    // Aborting at a backtick was the obvious fix and it was wrong: this shape is
    // everywhere in the READMEs this app previews.
    expect(renderMarkdownSafe("See *the `api.ts` file* for details.").html)
      .toContain("<em>the <code>api.ts</code> file</em>");
  });

  it("refuses an ambiguous run instead of swallowing the text between two", () => {
    const rendered = renderMarkdownSafe("*a*b*c*");

    expect(rendered.html).not.toContain("<em>a*b*c</em>");
    expect(rendered.html).toContain("*a*b*c*");
  });

  it("leaves glob patterns, arithmetic and identifiers alone", () => {
    const rendered = renderMarkdownSafe("Ignore **/*.spec.ts and 2*3*4 and scan_root_id entirely.");

    expect(rendered.html).not.toContain("<em>");
    expect(rendered.html).toContain("2*3*4");
    expect(rendered.html).toContain("scan_root_id");
  });

  it("closes emphasis that contains a bold run", () => {
    expect(renderMarkdownSafe("Read *the **whole** file* now.").html)
      .toContain("<em>the <strong>whole</strong> file</em>");
  });

  it("emphasises text that is not made of letters", () => {
    expect(renderMarkdownSafe("A *!!!* moment.").html).toContain("<em>!!!</em>");
  });

  it("bounds how far one marker searches, so an unpaired file stays fast", () => {
    const short = "word ".repeat(40).trim();
    expect(renderMarkdownSafe(`A *${short}* end.`).html).toContain("<em>");

    const beyond = "word ".repeat(200).trim();
    const rendered = renderMarkdownSafe(`A *${beyond}* end.`);
    expect(rendered.html).not.toContain("<em>");
    expect(rendered.html).toContain("word");
  });

  it("stays fast on a pathological line, because the reader blocks painting", () => {
    // renderMarkdownSafe is synchronous. Before the span bound, 15 KB of "*a "
    // cost ~180ms and a 40 KB line of alternating markers took MINUTES.
    const pathological = "*a ".repeat(5000);
    const started = Date.now();
    renderMarkdownSafe(pathological);
    expect(Date.now() - started).toBeLessThan(1000);
  });
});

// SECURITY_INVARIANTS.md requires the preview to sanitise HTML, execute no
// scripts and fetch no remote images. Emphasis recurses through renderInline,
// which escapes - these pin that it stays true for the new single-marker path.
describe("emphasis cannot become an injection vector", () => {
  it("escapes markup inside an emphasised run", () => {
    const rendered = renderMarkdownSafe("A *<script>alert(1)</script>* moment.");

    expect(rendered.html).not.toContain("<script>");
    expect(rendered.html).toContain("&lt;script&gt;");
  });

  it("escapes an img/onerror payload inside emphasis", () => {
    const rendered = renderMarkdownSafe('*<img src=x onerror="alert(1)">*');

    expect(rendered.html).not.toContain("<img");
    expect(rendered.html).not.toContain('onerror="');
  });

  it("does not let a marker smuggle an attribute into a real tag", () => {
    const rendered = renderMarkdownSafe('[l](a.md) *" onmouseover="x*');

    expect(rendered.html).not.toContain('onmouseover="x');
  });

  it("still blocks remote images when they sit inside emphasis", () => {
    const rendered = renderMarkdownSafe("*![x](https://example.invalid/a.png)*");

    expect(rendered.html).toContain("Remote image blocked");
    expect(rendered.html).not.toContain("example.invalid");
  });
});
