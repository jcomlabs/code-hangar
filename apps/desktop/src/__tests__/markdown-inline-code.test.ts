import { describe, expect, it } from "vitest";
import { inlineCodeDelimiters, inlineCodeSpan } from "../markdownInlineCode";
import { renderMarkdownSafe } from "../markdown";

describe("inline code text fidelity", () => {
  it("matches complete equal-length runs and preserves shorter ticks within code", () => {
    expect(renderMarkdownSafe("Use ``a`b`` here.").html).toBe("<p>Use <code>a`b</code> here.</p>");
    expect(renderMarkdownSafe("Use ```a``b`c``` here.").html).toBe("<p>Use <code>a``b`c</code> here.</p>");
  });

  it("does not reinterpret the tail of an unmatched run as a shorter opener", () => {
    expect(renderMarkdownSafe("Use ``a` here.").html).toBe("<p>Use ``a` here.</p>");
    expect(renderMarkdownSafe("Use `a`` here.").html).toBe("<p>Use `a`` here.</p>");
  });

  it("removes one padding space only when both ends are padded and content is not all spaces", () => {
    expect(renderMarkdownSafe("Use `` `name` ``.").html).toBe("<p>Use <code>`name`</code>.</p>");
    expect(renderMarkdownSafe("Use `  a  `.").html).toBe("<p>Use <code> a </code>.</p>");
    expect(renderMarkdownSafe("Use `   `.").html).toBe("<p>Use <code>   </code>.</p>");
    expect(renderMarkdownSafe("Use ` a`.").html).toBe("<p>Use <code> a</code>.</p>");
  });

  it("normalizes line separators inside a span without removing tabs", () => {
    const input = "``a\r\nb\rc\nd\te``";
    expect(inlineCodeSpan(input, 0, inlineCodeDelimiters(input)).body).toBe("a b c d\te");
  });

  it("leaves markup, links and HTML literal within matching spans", () => {
    const rendered = renderMarkdownSafe("Use ``<img src=x> **bold** [guide](docs/a.md)``.");
    expect(rendered.html).toContain("<code>&lt;img src=x&gt; **bold** [guide](docs/a.md)</code>");
    expect(rendered.links).toEqual([]);
    expect(rendered.html).not.toContain("<img");
    expect(rendered.html).not.toContain("<strong>");
  });

  it("continues ordinary formatting outside code and supports escaped table pipes in code", () => {
    expect(renderMarkdownSafe("**Read** ``a`b``.").html).toBe("<p><strong>Read</strong> <code>a`b</code>.</p>");
    expect(renderMarkdownSafe("| Name | Value |\n| --- | --- |\n| ``a\\|`b`` | end |").html).toContain("<td><code>a|`b</code></td><td>end</td>");
  });

  it("indexes each run once and keeps repeated complete spans independent", () => {
    const input = Array.from({ length: 1000 }, (_, index) => `value ${index}: \`\`a\`b\`\``).join(" ");
    const runs = inlineCodeDelimiters(input);
    expect(runs.get(2)).toHaveLength(2000);
    expect(runs.get(1)).toHaveLength(1000);
    expect(renderMarkdownSafe(input).html.match(/<code>a`b<\/code>/g)).toHaveLength(1000);
  });
});
