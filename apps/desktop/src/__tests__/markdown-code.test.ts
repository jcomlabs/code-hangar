import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { renderMarkdownSafe } from "../markdown";
import { AiMarkdown } from "../views/AiMarkdown";

describe("literal fenced code in the TS Markdown renderer", () => {
  it.each(["`", "~"])("closes %s fences only with the same marker and enough characters", (marker) => {
    const other = marker === "`" ? "~" : "`";
    const source = `${marker.repeat(4)}text\n${marker.repeat(3)}\n${other.repeat(5)}\n${marker.repeat(4)} trailing text\n# not a heading\n${marker.repeat(5)} \t\n# Real heading`;
    const rendered = renderMarkdownSafe(source);
    expect(rendered.html).toBe(`<pre><code class="language-text">${marker.repeat(3)}\n${other.repeat(5)}\n${marker.repeat(4)} trailing text\n# not a heading\n</code></pre><h1>Real heading</h1>`);
    expect(rendered.headings).toEqual(["Real heading"]);
    expect(rendered.links).toEqual([]);
  });

  it("keeps indentation, spaces, tabs and blank lines literal while normalizing code line separators to LF", () => {
    const body = "  const first = 1;  \r\n\tsecond\t\r\n\r\n    third \t\r\n";
    const rendered = renderMarkdownSafe(`\`\`\`ts\r\n${body}\`\`\``);
    expect(rendered.html).toBe('<pre><code class="language-ts">  const first = 1;  \n\tsecond\t\n\n    third \t\n</code></pre>');
    expect(renderMarkdownSafe("~~~text\rone\rtwo\r~~~").html).toBe('<pre><code class="language-text">one\ntwo\n</code></pre>');
  });

  it.each([
    ["```", ""], ["```\n", ""], ["```\n\n", "\n"],
    ["```\ncode", "code\n"], ["```\ncode\n", "code\n"],
    ["```\ncode\n\n", "code\n\n"], ["```\ncode\n```\n", "code\n"]
  ])("does not invent a blank line at the end of %j", (source, code) => {
    expect(renderMarkdownSafe(source).html).toBe(`<pre><code>${code}</code></pre>`);
  });

  it("emits only the escaped first info word as language metadata, never HTML attributes from the info string", () => {
    expect(renderMarkdownSafe('```tsx title="demo"\nconst a = 1;\n```').html).toBe('<pre><code class="language-tsx">const a = 1;\n</code></pre>');
    const escaped = renderMarkdownSafe('~~~x"onmouseover="synthetic <img src=x>\nsafe\n~~~');
    expect(escaped.html).toBe('<pre><code class="language-x&quot;onmouseover=&quot;synthetic">safe\n</code></pre>');
    expect(escaped.html).not.toContain(' onmouseover="');
    expect(escaped.html).not.toContain("<img");
    expect(renderMarkdownSafe("~~~a`b\ntext\n~~~").html).toContain('class="language-a&#96;b"');
    expect(renderMarkdownSafe("```a`b\nplain").html).not.toContain("<pre>");
  });

  it("does not collect links/headings or interpret comments, images or HTML inside either fence kind", () => {
    const source = "~~~md\n# literal heading\n[local](docs/a.md) ![remote](https://example.invalid/a.png)\n<!-- [literal](docs/b.md) -->\n<script>synthetic()</script>\n~~~\n[after](docs/c.md)";
    const rendered = renderMarkdownSafe(source, { localLinks: "inert" });
    expect(rendered.headings).toEqual([]);
    expect(rendered.links).toEqual([{ label: "after", target: "docs/c.md", isRemote: false }]);
    expect(rendered.html).toContain("[local](docs/a.md)");
    expect(rendered.html).toContain("&lt;!-- [literal](docs/b.md) --&gt;");
    expect(rendered.html).toContain("&lt;script&gt;synthetic()&lt;/script&gt;");
    expect(rendered.html).not.toContain("<script>");
    expect(rendered.html).not.toContain("<img");
    expect(rendered.html).not.toContain("data-local-path");
    expect(rendered.html).toContain('class="preview-local-link-inert">after</span>');
  });

  it("hides a comment OUTSIDE code while the fence above it stays literal", () => {
    // This used to assert the opposite, and the opposite was a leak: a comment
    // outside code was displayed verbatim and its link was collected, so a note
    // the author had hidden showed up in the preview and in the relationship
    // metadata. The native renderer never did that; this is the browser side
    // catching up. Inside a fence the comment is example code and stays visible,
    // which the cases above pin.
    const rendered = renderMarkdownSafe("~~~text\nliteral\n~~~\n\n<!-- [existing](docs/a.md) -->\n\n![remote](https://example.invalid/a.png)");
    expect(rendered.html).toContain('<pre><code class="language-text">literal\n</code></pre>');
    expect(rendered.html).not.toContain("&lt;!--");
    expect(rendered.html).not.toContain("docs/a.md");
    expect(rendered.html).toContain("Remote image blocked");
    expect(rendered.links).toEqual([{ label: "remote", target: "https://example.invalid/a.png", isRemote: true }]);
  });

  it("renders the same literal fence through the real AI Markdown component", () => {
    const html = renderToStaticMarkup(createElement(AiMarkdown, { text: "~~~~md\n~~~\n# code only  \n[local](docs/a.md)\n~~~~" }));
    expect(html).toContain('<pre><code class="language-md">~~~\n# code only  \n[local](docs/a.md)\n</code></pre>');
    expect(html).not.toContain("<h1>");
    expect(html).not.toContain("data-local-path");
  });
});
